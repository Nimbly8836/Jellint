import type { ComponentType, ReactNode } from "react"

import { CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { cn } from "@/lib/utils"

export interface PageHeaderProps {
  icon: ComponentType<{ className?: string }>
  iconTone?: string
  eyebrow?: string
  title: string
  description?: string
  inlineSlot?: ReactNode
  actions?: ReactNode
}

export function PageHeader({
  icon: Icon,
  iconTone = "bg-primary/15 text-primary ring-primary/30",
  title,
  description,
  inlineSlot,
  actions,
}: PageHeaderProps) {
  return (
    <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <div className="flex min-w-0 flex-wrap items-center gap-3">
        <div className="flex min-w-0 items-center gap-2.5">
          <div
            className={cn(
              "flex size-8 shrink-0 items-center justify-center rounded-xl ring-1 backdrop-blur-sm",
              iconTone
            )}
          >
            <Icon className="size-4" />
          </div>
          <h1 className="truncate text-lg font-semibold tracking-tight sm:text-xl">
            {title}
          </h1>
        </div>
        {inlineSlot}
        {description && !inlineSlot ? (
          <p className="hidden truncate text-xs text-muted-foreground md:block">
            {description}
          </p>
        ) : null}
      </div>

      {actions ? (
        <div className="flex flex-wrap items-center gap-2">{actions}</div>
      ) : null}
    </div>
  )
}

export interface UnderlineTabItem {
  value: string
  label: string
  count?: number
  meta?: string
  icon?: ComponentType<{ className?: string }>
}

export function UnderlineTabsBar({
  items,
  value,
  onValueChange,
  rightSlot,
}: {
  items: UnderlineTabItem[]
  value: string
  onValueChange: (next: string) => void
  rightSlot?: ReactNode
}) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border/70">
      <div
        role="tablist"
        className="-mb-px flex items-center gap-5 overflow-x-auto"
      >
        {items.map((item) => {
          const active = item.value === value
          const Icon = item.icon
          return (
            <button
              key={item.value}
              type="button"
              role="tab"
              aria-selected={active}
              onClick={() => onValueChange(item.value)}
              className={cn(
                "relative inline-flex shrink-0 cursor-pointer items-center gap-1.5 border-b-2 pb-2.5 pt-1 text-sm font-medium transition-colors",
                active
                  ? "border-primary text-foreground"
                  : "border-transparent text-muted-foreground hover:text-foreground"
              )}
            >
              {Icon ? <Icon className="size-3.5" /> : null}
              <span>{item.label}</span>
              {typeof item.count === "number" ? (
                <span
                  className={cn(
                    "rounded-full px-1.5 py-0.5 text-[11px] leading-none tabular-nums",
                    active
                      ? "bg-primary/15 text-primary"
                      : "bg-muted/80 text-muted-foreground"
                  )}
                >
                  {item.count}
                </span>
              ) : null}
              {item.meta ? (
                <span className="hidden text-[11px] text-muted-foreground tabular-nums xl:inline">
                  {item.meta}
                </span>
              ) : null}
            </button>
          )
        })}
      </div>
      {rightSlot ? <div className="pb-2">{rightSlot}</div> : null}
    </div>
  )
}

export interface SegmentedFilterItem {
  value: string
  label: string
  count?: number
  tone?: "default" | "warning" | "destructive" | "success"
}

export function SegmentedFilterBar({
  items,
  value,
  onValueChange,
  rightSlot,
}: {
  items: SegmentedFilterItem[]
  value: string
  onValueChange: (next: string) => void
  rightSlot?: ReactNode
}) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-2.5">
      <div className="inline-flex max-w-full flex-wrap items-center gap-1 rounded-xl border border-border/75 bg-card/75 p-1 backdrop-blur-sm">
        {items.map((item) => {
          const active = item.value === value
          const badgeTone = active
            ? "bg-primary/20 text-primary"
            : item.tone === "destructive" && (item.count ?? 0) > 0
              ? "bg-destructive/15 text-destructive"
              : item.tone === "warning" && (item.count ?? 0) > 0
                ? "bg-warning/15 text-warning"
                : "bg-muted text-muted-foreground"
          return (
            <button
              key={item.value}
              type="button"
              onClick={() => onValueChange(item.value)}
              className={cn(
                "inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-2.5 py-1 text-xs font-medium transition-colors",
                active
                  ? "bg-primary/15 text-primary shadow-2xs"
                  : "text-muted-foreground hover:bg-accent/60 hover:text-foreground"
              )}
            >
              <span>{item.label}</span>
              {typeof item.count === "number" ? (
                <span
                  className={cn(
                    "rounded-full px-1.5 py-0.5 text-[10px] leading-none tabular-nums",
                    badgeTone
                  )}
                >
                  {item.count}
                </span>
              ) : null}
            </button>
          )
        })}
      </div>
      {rightSlot ? (
        <div className="flex flex-wrap items-center gap-2">{rightSlot}</div>
      ) : null}
    </div>
  )
}

export interface KpiStripItem {
  label: string
  value: string
  icon: ComponentType<{ className?: string }>
  tone: string
  onClick?: () => void
  active?: boolean
}

export function KpiStrip({
  items,
  columnsClass,
}: {
  items: KpiStripItem[]
  columnsClass?: string
}) {
  const defaultCols =
    items.length <= 4
      ? "grid-cols-2 sm:grid-cols-4"
      : items.length <= 6
        ? "grid-cols-2 sm:grid-cols-3 lg:grid-cols-6"
        : "grid-cols-2 sm:grid-cols-3 md:grid-cols-5 xl:grid-cols-10"

  return (
    <div className="rounded-2xl border border-border/80 bg-card/85 px-4 py-3 shadow-xs backdrop-blur-sm">
      <div className={cn("grid gap-x-4 gap-y-3", columnsClass ?? defaultCols)}>
        {items.map(({ label, value, icon: Icon, tone, onClick, active }) => {
          const Comp = onClick ? "button" : "div"
          return (
            <Comp
              key={label}
              {...(onClick ? { type: "button" as const, onClick } : {})}
              className={cn(
                "flex min-w-0 items-center gap-2.5 rounded-xl text-left transition-colors",
                onClick && "cursor-pointer px-1.5 py-1 -mx-1.5 -my-1 hover:bg-accent/60",
                active && "bg-primary/10 ring-1 ring-primary/25"
              )}
            >
              <div
                className={cn(
                  "flex size-8 shrink-0 items-center justify-center rounded-full",
                  tone
                )}
              >
                <Icon className="size-3.5" />
              </div>
              <div className="flex min-w-0 flex-col leading-tight">
                <span className="truncate text-sm font-semibold tracking-tight tabular-nums">
                  {value}
                </span>
                <span className="truncate text-[11px] text-muted-foreground">
                  {label}
                </span>
              </div>
            </Comp>
          )
        })}
      </div>
    </div>
  )
}

export function BentoCardHeader({
  icon: Icon,
  iconTone = "bg-primary/15 text-primary",
  title,
  description,
  action,
}: {
  icon: ComponentType<{ className?: string }>
  iconTone?: string
  title: ReactNode
  description?: ReactNode
  action?: ReactNode
}) {
  return (
    <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-3 pb-2">
      <div className="flex min-w-0 items-start gap-2.5">
        <div
          className={cn(
            "mt-0.5 flex size-7 shrink-0 items-center justify-center rounded-lg",
            iconTone
          )}
        >
          <Icon className="size-4" />
        </div>
        <div className="flex min-w-0 flex-col gap-0.5">
          <CardTitle className="text-sm font-semibold tracking-tight">
            {title}
          </CardTitle>
          {description ? (
            <CardDescription className="text-xs leading-relaxed">
              {description}
            </CardDescription>
          ) : null}
        </div>
      </div>
      {action ? <div className="flex items-center gap-2">{action}</div> : null}
    </CardHeader>
  )
}
