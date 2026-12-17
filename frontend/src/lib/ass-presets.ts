import type { AssAppearanceConfig } from "@/lib/api"
import { DEFAULT_ASS_APPEARANCE } from "@/lib/api"
import { loadThemePreferences, type AccentPreset } from "@/lib/theme"

function rgbHex(r: number, g: number, b: number): string {
  const to2 = (n: number) => n.toString(16).padStart(2, "0").toUpperCase()
  return `#${to2(r)}${to2(g)}${to2(b)}`
}

export interface SystemSubtitleSwatch {
  id: string
  label: string
  /** CSS OKLch color aligned with Jellint's single-hue token system (used for UI swatch rendering) */
  cssOklch: string
  /** ASS-compatible sRGB value serialized into AssAppearanceConfig for libass/Jellyfin */
  assColor: string
}

/**
 * Subtitle text colors derived strictly from Jellint's OKLch design tokens & 6 theme accents
 * (high-luminance variants tuned for dark/bright video readability over dark outlines).
 */
export const SYSTEM_SUBTITLE_TEXT_COLORS: ReadonlyArray<SystemSubtitleSwatch> = [
  {
    id: "foreground",
    label: "纯净白",
    cssOklch: "oklch(0.985 0.004 248)",
    assColor: rgbHex(250, 251, 253),
  },
  {
    id: "amber",
    label: "琥珀金",
    cssOklch: "oklch(0.91 0.125 84)",
    assColor: rgbHex(255, 226, 138),
  },
  {
    id: "sky",
    label: "星际蓝",
    cssOklch: "oklch(0.89 0.075 238)",
    assColor: rgbHex(186, 230, 253),
  },
  {
    id: "cyan",
    label: "青碧",
    cssOklch: "oklch(0.91 0.08 202)",
    assColor: rgbHex(165, 243, 252),
  },
  {
    id: "emerald",
    label: "翡翠",
    cssOklch: "oklch(0.9 0.085 158)",
    assColor: rgbHex(167, 243, 208),
  },
  {
    id: "indigo",
    label: "靛紫",
    cssOklch: "oklch(0.87 0.075 275)",
    assColor: rgbHex(199, 210, 254),
  },
  {
    id: "rose",
    label: "珊瑚粉",
    cssOklch: "oklch(0.88 0.075 12)",
    assColor: rgbHex(254, 205, 211),
  },
  {
    id: "cream",
    label: "暖米护眼",
    cssOklch: "oklch(0.93 0.038 86)",
    assColor: rgbHex(243, 232, 200),
  },
  {
    id: "silver",
    label: "银雾灰",
    cssOklch: "oklch(0.86 0.014 252)",
    assColor: rgbHex(203, 213, 225),
  },
]

/**
 * Subtitle outline/border colors matched to Jellint's 5 dark surface presets.
 */
export const SYSTEM_SUBTITLE_OUTLINE_COLORS: ReadonlyArray<SystemSubtitleSwatch> = [
  {
    id: "onyx",
    label: "曜石纯黑",
    cssOklch: "oklch(0.115 0.003 250)",
    assColor: rgbHex(0, 0, 0),
  },
  {
    id: "carbon",
    label: "碳黑",
    cssOklch: "oklch(0.186 0.011 248)",
    assColor: rgbHex(17, 24, 39),
  },
  {
    id: "midnight",
    label: "午夜深蓝",
    cssOklch: "oklch(0.188 0.032 266)",
    assColor: rgbHex(18, 24, 43),
  },
  {
    id: "graphite",
    label: "暖石墨",
    cssOklch: "oklch(0.188 0.007 72)",
    assColor: rgbHex(28, 26, 23),
  },
]

function swatchColor(list: ReadonlyArray<SystemSubtitleSwatch>, id: string): string {
  return list.find((s) => s.id === id)?.assColor ?? list[0].assColor
}

function accentToSwatchId(accent: AccentPreset): string {
  switch (accent) {
    case "sky":
      return "sky"
    case "indigo":
      return "indigo"
    case "emerald":
      return "emerald"
    case "amber":
      return "amber"
    case "rose":
      return "rose"
    case "cyan":
      return "cyan"
    default:
      return "sky"
  }
}

export interface AssClassicPreset {
  id: string
  label: string
  badge?: string
  description: string
  targetSwatchOklch: string
  originalSwatchOklch: string
  style: AssAppearanceConfig
}

export function buildAssClassicPresets(activeAccent?: AccentPreset): AssClassicPreset[] {
  const accent = activeAccent ?? loadThemePreferences().accent
  const accentId = accentToSwatchId(accent)
  const accentSwatch =
    SYSTEM_SUBTITLE_TEXT_COLORS.find((s) => s.id === accentId) ??
    SYSTEM_SUBTITLE_TEXT_COLORS[2]

  const white = swatchColor(SYSTEM_SUBTITLE_TEXT_COLORS, "foreground")
  const amber = swatchColor(SYSTEM_SUBTITLE_TEXT_COLORS, "amber")
  const sky = swatchColor(SYSTEM_SUBTITLE_TEXT_COLORS, "sky")
  const cyan = swatchColor(SYSTEM_SUBTITLE_TEXT_COLORS, "cyan")
  const cream = swatchColor(SYSTEM_SUBTITLE_TEXT_COLORS, "cream")
  const silver = swatchColor(SYSTEM_SUBTITLE_TEXT_COLORS, "silver")

  const onyx = swatchColor(SYSTEM_SUBTITLE_OUTLINE_COLORS, "onyx")
  const carbon = swatchColor(SYSTEM_SUBTITLE_OUTLINE_COLORS, "carbon")
  const midnight = swatchColor(SYSTEM_SUBTITLE_OUTLINE_COLORS, "midnight")
  const graphite = swatchColor(SYSTEM_SUBTITLE_OUTLINE_COLORS, "graphite")

  const okWhite = "oklch(0.985 0.004 248)"
  const okAmber = "oklch(0.91 0.125 84)"
  const okSky = "oklch(0.89 0.075 238)"
  const okCyan = "oklch(0.91 0.08 202)"
  const okCream = "oklch(0.93 0.038 86)"
  const okSilver = "oklch(0.86 0.014 252)"

  return [
    {
      id: "classic_fansub",
      label: "经典字幕组（琥珀双语）",
      badge: "经典",
      description: "琥珀暖金中字 + 纯白原文，主次一眼分清，亮暗画面皆稳",
      targetSwatchOklch: okAmber,
      originalSwatchOklch: okWhite,
      style: {
        ...DEFAULT_ASS_APPEARANCE,
        chinese_font_size: 64,
        chinese_primary_color: amber,
        chinese_outline_color: onyx,
        chinese_bold: true,
        chinese_outline: 3,
        chinese_shadow: 1,
        original_font_size: 46,
        original_primary_color: white,
        original_outline_color: onyx,
        original_bold: false,
        original_outline: 2,
        original_shadow: 1,
        bilingual_margin_v: 22,
        note_font_size: 46,
        note_primary_color: sky,
        note_outline_color: onyx,
        note_bold: true,
        note_outline: 3,
        note_shadow: 2,
        note_margin_v: 30,
      },
    },
    {
      id: "streaming_clean",
      label: "流媒体纯净白",
      badge: "推荐",
      description: "Netflix / Apple TV 极简风格，纯白译文配银灰原文，克制不抢戏",
      targetSwatchOklch: okWhite,
      originalSwatchOklch: okSilver,
      style: {
        ...DEFAULT_ASS_APPEARANCE,
        chinese_font_size: 60,
        chinese_primary_color: white,
        chinese_outline_color: onyx,
        chinese_bold: true,
        chinese_outline: 2,
        chinese_shadow: 2,
        original_font_size: 44,
        original_primary_color: silver,
        original_outline_color: onyx,
        original_bold: false,
        original_outline: 2,
        original_shadow: 1,
        bilingual_margin_v: 26,
        note_font_size: 44,
        note_primary_color: amber,
        note_outline_color: onyx,
        note_bold: true,
        note_outline: 2,
        note_shadow: 2,
        note_margin_v: 28,
      },
    },
    {
      id: "system_accent",
      label: "跟随系统主题色",
      badge: "系统配色",
      description: "自动同步 Jellint 当前界面主题强调色，与整站视觉浑然一体",
      targetSwatchOklch: accentSwatch.cssOklch,
      originalSwatchOklch: okWhite,
      style: {
        ...DEFAULT_ASS_APPEARANCE,
        chinese_font_size: 62,
        chinese_primary_color: accentSwatch.assColor,
        chinese_outline_color: carbon,
        chinese_bold: true,
        chinese_outline: 3,
        chinese_shadow: 1,
        original_font_size: 45,
        original_primary_color: white,
        original_outline_color: carbon,
        original_bold: false,
        original_outline: 2,
        original_shadow: 1,
        bilingual_margin_v: 24,
        note_font_size: 44,
        note_primary_color: accentSwatch.assColor,
        note_outline_color: carbon,
        note_bold: true,
        note_outline: 2,
        note_shadow: 2,
        note_margin_v: 28,
      },
    },
    {
      id: "imax_cinema",
      label: "IMAX 影院银灰",
      description: "柔亮银白译文 + 冷银灰原文 + 深投影细描边，适合暗房大屏电影",
      targetSwatchOklch: okWhite,
      originalSwatchOklch: okSilver,
      style: {
        ...DEFAULT_ASS_APPEARANCE,
        chinese_font_size: 58,
        chinese_primary_color: white,
        chinese_outline_color: carbon,
        chinese_bold: false,
        chinese_outline: 2,
        chinese_shadow: 3,
        original_font_size: 42,
        original_primary_color: silver,
        original_outline_color: carbon,
        original_bold: false,
        original_outline: 1,
        original_shadow: 2,
        bilingual_margin_v: 32,
        note_font_size: 42,
        note_primary_color: silver,
        note_outline_color: carbon,
        note_bold: false,
        note_outline: 2,
        note_shadow: 2,
        note_margin_v: 32,
      },
    },
    {
      id: "anime_crisp",
      label: "日漫番剧清透风",
      description: "圆润纯白粗黑描边 + 星际天青原文与科普注释，复杂作画依然锐利",
      targetSwatchOklch: okWhite,
      originalSwatchOklch: okSky,
      style: {
        ...DEFAULT_ASS_APPEARANCE,
        chinese_font_size: 66,
        chinese_primary_color: white,
        chinese_outline_color: midnight,
        chinese_bold: true,
        chinese_outline: 3,
        chinese_shadow: 1,
        original_font_size: 46,
        original_primary_color: sky,
        original_outline_color: midnight,
        original_bold: true,
        original_outline: 2,
        original_shadow: 1,
        bilingual_margin_v: 22,
        note_font_size: 46,
        note_primary_color: sky,
        note_outline_color: midnight,
        note_bold: true,
        note_outline: 3,
        note_shadow: 1,
        note_margin_v: 28,
      },
    },
    {
      id: "oled_night",
      label: "OLED 夜间暖米护眼",
      description: "降低纯白刺眼峰值，暖米色译文配暖石墨柔边，关灯深夜追剧不累眼",
      targetSwatchOklch: okCream,
      originalSwatchOklch: okSilver,
      style: {
        ...DEFAULT_ASS_APPEARANCE,
        chinese_font_size: 60,
        chinese_primary_color: cream,
        chinese_outline_color: graphite,
        chinese_bold: true,
        chinese_outline: 3,
        chinese_shadow: 1,
        original_font_size: 44,
        original_primary_color: silver,
        original_outline_color: graphite,
        original_bold: false,
        original_outline: 2,
        original_shadow: 1,
        bilingual_margin_v: 24,
        note_font_size: 44,
        note_primary_color: cream,
        note_outline_color: graphite,
        note_bold: true,
        note_outline: 2,
        note_shadow: 1,
        note_margin_v: 30,
      },
    },
    {
      id: "living_room_tv",
      label: "客厅电视远距大字",
      description: "放大字号并加厚曜石黑边，专为客厅沙发 3 米外大屏电视优化",
      targetSwatchOklch: okAmber,
      originalSwatchOklch: okWhite,
      style: {
        ...DEFAULT_ASS_APPEARANCE,
        chinese_font_size: 72,
        chinese_primary_color: amber,
        chinese_outline_color: onyx,
        chinese_bold: true,
        chinese_outline: 4,
        chinese_shadow: 2,
        original_font_size: 52,
        original_primary_color: white,
        original_outline_color: onyx,
        original_bold: true,
        original_outline: 3,
        original_shadow: 1,
        bilingual_margin_v: 26,
        note_font_size: 50,
        note_primary_color: white,
        note_outline_color: onyx,
        note_bold: true,
        note_outline: 3,
        note_shadow: 2,
        note_margin_v: 32,
      },
    },
    {
      id: "documentary_bilingual",
      label: "纪录片 / 外语学习青白",
      description: "纯白中文 + 青碧醒目原文 + 琥珀顶部术语注释，适合精听与学外语",
      targetSwatchOklch: okWhite,
      originalSwatchOklch: okCyan,
      style: {
        ...DEFAULT_ASS_APPEARANCE,
        chinese_font_size: 60,
        chinese_primary_color: white,
        chinese_outline_color: carbon,
        chinese_bold: true,
        chinese_outline: 2,
        chinese_shadow: 2,
        original_font_size: 48,
        original_primary_color: cyan,
        original_outline_color: carbon,
        original_bold: true,
        original_outline: 2,
        original_shadow: 1,
        bilingual_margin_v: 24,
        note_font_size: 45,
        note_primary_color: amber,
        note_outline_color: carbon,
        note_bold: true,
        note_outline: 2,
        note_shadow: 2,
        note_margin_v: 28,
      },
    },
  ]
}

export function isMatchingAssPreset(
  current: AssAppearanceConfig,
  preset: AssAppearanceConfig
): boolean {
  return (
    current.chinese_font_size === preset.chinese_font_size &&
    current.chinese_primary_color.toUpperCase() ===
      preset.chinese_primary_color.toUpperCase() &&
    current.chinese_outline_color.toUpperCase() ===
      preset.chinese_outline_color.toUpperCase() &&
    current.chinese_bold === preset.chinese_bold &&
    current.chinese_outline === preset.chinese_outline &&
    current.original_font_size === preset.original_font_size &&
    current.original_primary_color.toUpperCase() ===
      preset.original_primary_color.toUpperCase() &&
    current.bilingual_margin_v === preset.bilingual_margin_v
  )
}
