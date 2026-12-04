use crate::config::Engine;
use anyhow::{Result, bail};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

pub const METRICS: usize = 6;
pub type Values = [Option<f64>; METRICS];

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub time: i64,
    pub engine: Engine,
    // TTFT (ms), output rate (tok/s), KV pressure (%), queued, running, end-to-end (ms).
    pub values: Values,
    pub supported: [bool; METRICS],
}

type Families<'a> = HashMap<&'a str, BTreeMap<String, f64>>;

pub struct Scrape<'a> {
    pub engine: Engine,
    metrics: Families<'a>,
}

impl<'a> Scrape<'a> {
    pub fn parse(raw: &'a str, configured: Engine) -> Result<Self> {
        let mut metrics: Families<'_> = HashMap::new();
        for line in raw.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((name, rest)) = split_name(line) else {
                continue;
            };
            let (labels, value) = match rest.strip_prefix('{') {
                Some(rest) => {
                    let Some((labels, value)) = split_labels(rest) else {
                        continue;
                    };
                    if matches!(name, "sglang:num_running_reqs" | "sglang:num_queue_reqs")
                        && labels.iter().any(|(key, _)| *key == "priority")
                    {
                        continue;
                    }
                    (labels, value)
                }
                None => (Vec::new(), rest),
            };
            let Some(value) = value
                .split_ascii_whitespace()
                .next()
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite())
            else {
                continue;
            };
            let key = labels
                .into_iter()
                .map(|(key, value)| format!("{key}=\"{value}\","))
                .collect();
            metrics.entry(name).or_default().insert(key, value);
        }
        if metrics.is_empty() {
            bail!("响应未包含有效的 Prometheus 指标");
        }
        let has = |prefix: &str| metrics.keys().any(|key| key.starts_with(prefix));
        let engine = match configured {
            Engine::Auto if has("strata:") => Engine::Strata,
            Engine::Auto if has("ninfer_") || has("ninfer:") => Engine::Ninfer,
            Engine::Auto if has("sglang:") => Engine::Sglang,
            Engine::Auto if has("llamacpp:") => Engine::LlamaCpp,
            Engine::Auto if has("vllm:") => Engine::Vllm,
            other => other,
        };
        Ok(Self { engine, metrics })
    }

    pub fn normalize(&self, time: i64, previous: &Counters, elapsed: f64) -> (Sample, Counters) {
        let (generation, ttft, latency, kv, queued, running, rate) = match self.engine {
            Engine::Auto => (None, None, None, None, None, None, None),
            Engine::Vllm | Engine::Strata => (
                self.family(&["vllm:generation_tokens_total", "vllm:generation_tokens"]),
                self.histogram(&["vllm:time_to_first_token_seconds"]),
                self.histogram(&["vllm:e2e_request_latency_seconds"]),
                self.max(&["vllm:kv_cache_usage_perc", "vllm:gpu_cache_usage_perc"]),
                self.sum(&["vllm:num_requests_waiting"]),
                self.sum(&["vllm:num_requests_running"]),
                None,
            ),
            Engine::Sglang => (
                self.family(&["sglang:generation_tokens_total"]),
                self.histogram(&["sglang:time_to_first_token_seconds"]),
                self.histogram(&["sglang:e2e_request_latency_seconds"]),
                self.max(&[
                    "sglang:total_kv_bytes_usage",
                    "sglang:full_token_usage",
                    "sglang:token_usage",
                ]),
                self.sum(&["sglang:num_queue_reqs"]),
                self.sum(&["sglang:num_running_reqs"]),
                self.sum(&["sglang:gen_throughput"]),
            ),
            Engine::Ninfer => (
                self.family(&[
                    "ninfer_generation_tokens_total",
                    "ninfer:generation_tokens_total",
                    "llamacpp:tokens_predicted_total",
                ]),
                self.histogram(&[
                    "ninfer_time_to_first_token_seconds",
                    "ninfer:time_to_first_token_seconds",
                ]),
                self.histogram(&[
                    "ninfer_request_duration_seconds",
                    "ninfer:e2e_request_latency_seconds",
                ]),
                self.max(&[
                    "ninfer:kv_cache_usage_ratio",
                    "ninfer_kv_cache_usage_ratio",
                    "llamacpp:kv_cache_usage_ratio",
                ]),
                self.sum(&[
                    "ninfer_requests_waiting",
                    "ninfer:num_requests_waiting",
                    "llamacpp:requests_deferred",
                ]),
                self.sum(&[
                    "ninfer_requests_running",
                    "ninfer:num_requests_running",
                    "llamacpp:requests_processing",
                ]),
                None,
            ),
            Engine::LlamaCpp => (
                self.family(&["llamacpp:tokens_predicted_total"]),
                None,
                None,
                self.max(&["llamacpp:kv_cache_usage_ratio"]),
                self.sum(&["llamacpp:requests_deferred"]),
                self.sum(&["llamacpp:requests_processing"]),
                self.sum(&["llamacpp:predicted_tokens_seconds"]),
            ),
        };
        let current = Counters {
            generation: generation.cloned(),
            ttft: ttft.map(|(sum, count)| (sum.clone(), count.clone())),
            latency: latency.map(|(sum, count)| (sum.clone(), count.clone())),
        };
        let output_rate = if generation.is_some() {
            delta(previous.generation.as_ref(), generation)
                .filter(|_| elapsed > 0.0)
                .map(|value| value / elapsed)
        } else {
            rate
        };
        let values = [
            window_mean(previous.ttft.as_ref(), ttft),
            output_rate,
            kv.filter(|value| (0.0..=1.0).contains(value))
                .map(|value| value * 100.0),
            queued,
            running,
            window_mean(previous.latency.as_ref(), latency),
        ]
        .map(|value| value.filter(|v| v.is_finite() && *v >= 0.0));
        (
            Sample {
                time,
                engine: self.engine,
                values,
                supported: [
                    ttft.is_some(),
                    generation.is_some() || rate.is_some(),
                    kv.is_some(),
                    queued.is_some(),
                    running.is_some(),
                    latency.is_some(),
                ],
            },
            current,
        )
    }

    fn family(&self, aliases: &[&str]) -> Option<&Counter> {
        aliases.iter().find_map(|&name| self.metrics.get(name))
    }

    fn sum(&self, aliases: &[&str]) -> Option<f64> {
        self.family(aliases).map(|series| series.values().sum())
    }

    fn max(&self, aliases: &[&str]) -> Option<f64> {
        self.family(aliases)?.values().copied().reduce(f64::max)
    }

    fn histogram(&self, aliases: &[&str]) -> Option<(&Counter, &Counter)> {
        aliases.iter().find_map(|alias| {
            let sum = self.metrics.get(format!("{alias}_sum").as_str())?;
            let count = self.metrics.get(format!("{alias}_count").as_str())?;
            Some((sum, count))
        })
    }
}

fn split_name(line: &str) -> Option<(&str, &str)> {
    let boundary = line.find(|c: char| c == '{' || c.is_ascii_whitespace())?;
    let name = &line[..boundary];
    let mut bytes = name.bytes();
    let valid = |b: u8| b.is_ascii_alphabetic() || matches!(b, b'_' | b':');
    if !bytes.next().is_some_and(valid) || !bytes.all(|b| valid(b) || b.is_ascii_digit()) {
        return None;
    }
    Some((name, &line[boundary..]))
}

fn split_labels(mut text: &str) -> Option<(Vec<(&str, &str)>, &str)> {
    let mut labels = Vec::new();
    loop {
        text = text.trim_start();
        if let Some(rest) = text.strip_prefix('}') {
            labels.sort_unstable();
            return Some((labels, rest));
        }
        let (key, value) = text.split_once('=')?;
        let value = value.trim_start().strip_prefix('"')?;
        let mut escaped = false;
        let end = value.bytes().position(|byte| {
            let is_end = byte == b'"' && !escaped;
            escaped = byte == b'\\' && !escaped;
            is_end
        })?;
        labels.push((key.trim(), &value[..end]));
        text = value[end + 1..].trim_start();
        if let Some(rest) = text.strip_prefix(',') {
            text = rest;
        } else if !text.starts_with('}') {
            return None;
        }
    }
}

type Counter = BTreeMap<String, f64>;

#[derive(Default)]
pub struct Counters {
    generation: Option<Counter>,
    ttft: Option<(Counter, Counter)>,
    latency: Option<(Counter, Counter)>,
}

fn delta(previous: Option<&Counter>, current: Option<&Counter>) -> Option<f64> {
    let previous = previous?;
    let current = current?;
    if previous.len() != current.len() {
        return None;
    }
    current.iter().try_fold(0.0, |total, (key, value)| {
        let diff = value - previous.get(key)?;
        (diff >= 0.0).then_some(total + diff)
    })
}

fn window_mean(
    previous: Option<&(Counter, Counter)>,
    current: Option<(&Counter, &Counter)>,
) -> Option<f64> {
    let (old_sum, old_count) = previous?;
    let (sum, count) = current?;
    let count = delta(Some(old_count), Some(count))?;
    (count > 0.0).then_some(delta(Some(old_sum), Some(sum))? * 1_000.0 / count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculates_window_deltas_and_ignores_resets() {
        let before = r#"
            vllm:generation_tokens_total{model_name="test \"a\" }",engine="0"} 100
            vllm:time_to_first_token_seconds_count 10
            vllm:time_to_first_token_seconds_sum 2.0
        "#;
        let after = r#"
            vllm:generation_tokens_total{engine="0",model_name="test \"a\" }"} 150
            vllm:time_to_first_token_seconds_count 12
            vllm:time_to_first_token_seconds_sum 2.5
            vllm:kv_cache_usage_perc 0.4
            vllm:num_requests_waiting 3
        "#;
        let (_, old) =
            Scrape::parse(before, Engine::Auto)
                .unwrap()
                .normalize(0, &Counters::default(), 0.0);
        let (sample, new) = Scrape::parse(after, Engine::Auto)
            .unwrap()
            .normalize(500, &old, 0.5);
        assert_eq!(
            sample.values[..4],
            [Some(250.0), Some(100.0), Some(40.0), Some(3.0)]
        );
        let (sample, _) = Scrape::parse(before, Engine::Auto)
            .unwrap()
            .normalize(1_000, &new, 0.5);
        assert_eq!(sample.values[..2], [None, None]);
    }

    #[test]
    fn recognizes_all_engine_profiles() {
        for (raw, expected) in [
            (
                "strata:version 1\nvllm:num_requests_running 5",
                Engine::Strata,
            ),
            ("ninfer_requests_running 5", Engine::Ninfer),
            ("llamacpp:requests_processing 5", Engine::LlamaCpp),
            (
                "sglang:num_running_reqs 5\nsglang:num_running_reqs{priority=\"1\"} 5",
                Engine::Sglang,
            ),
        ] {
            let (sample, _) =
                Scrape::parse(raw, Engine::Auto)
                    .unwrap()
                    .normalize(0, &Counters::default(), 0.0);
            assert_eq!(sample.engine, expected);
            assert_eq!(sample.values[4], Some(5.0));
        }
    }

    #[test]
    fn reads_ninfer_compatibility_metrics_without_inventing_latency() {
        let before = "ninfer:requests_total 2\nllamacpp:tokens_predicted_total 200";
        let after = "ninfer:requests_total 3\nllamacpp:tokens_predicted_total 260\n\
                     llamacpp:kv_cache_usage_ratio 0.125\nllamacpp:requests_deferred 2\n\
                     llamacpp:requests_processing 1";
        let (first, counters) =
            Scrape::parse(before, Engine::Auto)
                .unwrap()
                .normalize(0, &Counters::default(), 0.0);
        assert!(first.supported[1]);
        assert_eq!(first.values[1], None);
        let (sample, _) = Scrape::parse(after, Engine::Auto)
            .unwrap()
            .normalize(500, &counters, 0.5);
        assert_eq!(sample.engine, Engine::Ninfer);
        assert_eq!(
            sample.values,
            [None, Some(120.0), Some(12.5), Some(2.0), Some(1.0), None]
        );
        assert_eq!(sample.supported, [false, true, true, true, true, false]);
    }
}
