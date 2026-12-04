import { createContext, useContext } from "react"

export type Language = "zh-CN" | "en"
export type Translate = (chinese: string, english: string) => string

const translations: Record<Language, Translate> = {
  "zh-CN": (chinese) => chinese,
  en: (_, english) => english,
}

export const LanguageContext = createContext<Language>("zh-CN")
export function useLocale() {
  const language = useContext(LanguageContext)
  return { language, t: translations[language] }
}
