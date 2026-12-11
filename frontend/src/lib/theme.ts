export type ThemeMode = "dark" | "light"
export type SurfacePreset = "carbon" | "onyx" | "slate" | "midnight" | "graphite"
export type AccentPreset = "sky" | "indigo" | "emerald" | "amber" | "rose" | "cyan"

export interface ThemePreferences {
  mode: ThemeMode
  surface: SurfacePreset
  accent: AccentPreset
}

export const THEME_MODE_KEY = "jellint-theme"
export const THEME_SURFACE_KEY = "jellint-surface"
export const THEME_ACCENT_KEY = "jellint-accent"

export const SURFACE_OPTIONS: Array<{
  id: SurfacePreset
  label: string
  swatch: string
}> = [
  { id: "carbon", label: "碳黑", swatch: "oklch(0.186 0.011 248)" },
  { id: "onyx", label: "曜石", swatch: "oklch(0.145 0.003 250)" },
  { id: "slate", label: "岩板", swatch: "oklch(0.196 0.02 256)" },
  { id: "midnight", label: "午夜蓝", swatch: "oklch(0.188 0.032 266)" },
  { id: "graphite", label: "暖石墨", swatch: "oklch(0.188 0.007 72)" },
]

export const ACCENT_OPTIONS: Array<{
  id: AccentPreset
  label: string
  swatch: string
}> = [
  { id: "sky", label: "星际蓝", swatch: "oklch(0.69 0.165 248)" },
  { id: "indigo", label: "靛紫", swatch: "oklch(0.69 0.175 275)" },
  { id: "emerald", label: "翡翠", swatch: "oklch(0.72 0.165 156)" },
  { id: "amber", label: "琥珀", swatch: "oklch(0.77 0.16 70)" },
  { id: "rose", label: "珊瑚红", swatch: "oklch(0.71 0.185 12)" },
  { id: "cyan", label: "青碧", swatch: "oklch(0.74 0.145 200)" },
]

export function loadThemePreferences(): ThemePreferences {
  let mode: ThemeMode = "dark"
  let surface: SurfacePreset = "carbon"
  let accent: AccentPreset = "sky"
  try {
    const savedMode = localStorage.getItem(THEME_MODE_KEY)
    if (savedMode === "light" || savedMode === "dark") mode = savedMode

    const savedSurface = localStorage.getItem(THEME_SURFACE_KEY) as SurfacePreset | null
    if (savedSurface && SURFACE_OPTIONS.some((o) => o.id === savedSurface)) {
      surface = savedSurface
    }

    const savedAccent = localStorage.getItem(THEME_ACCENT_KEY) as AccentPreset | null
    if (savedAccent && ACCENT_OPTIONS.some((o) => o.id === savedAccent)) {
      accent = savedAccent
    }
  } catch {
    // ignore storage errors
  }
  return { mode, surface, accent }
}

export function applyThemePreferences(prefs: ThemePreferences) {
  const root = document.documentElement
  root.classList.toggle("dark", prefs.mode === "dark")
  root.dataset.surface = prefs.surface
  root.dataset.accent = prefs.accent
  try {
    localStorage.setItem(THEME_MODE_KEY, prefs.mode)
    localStorage.setItem(THEME_SURFACE_KEY, prefs.surface)
    localStorage.setItem(THEME_ACCENT_KEY, prefs.accent)
  } catch {
    // ignore storage errors
  }
}
