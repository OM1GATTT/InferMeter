# InferMeter third-party notices

InferMeter's own code and documentation are licensed under the MIT + NO CLAUDE License (MITNC-1.0). See the accompanying LICENSE file. Linked or bundled third-party components keep their own licenses and notices.

- DuckDB is linked as a native library. Its upstream MIT notice is included with release artifacts. [DuckDB license](https://github.com/duckdb/duckdb/blob/v2.0.1/LICENSE)
- Inter is distributed via Fontsource under the SIL Open Font License. The build's frontend notice includes the full font license.
- The frontend build includes packages such as React, Apache ECharts and Lucide. The package-level notices generated from the installed lockfile accompany release artifacts.
- The Windows and Linux builds include Rust libraries. Release notices include the relevant files from their Cargo sources. Container base-image operating system packages retain the notices provided with their distribution.
- Model weights and inference runtimes referenced by the model-kit scripts are fetched separately. Consult their respective publisher licenses before redistribution.
