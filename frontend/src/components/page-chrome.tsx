import type { ComponentType, ReactNode } from "react"

import { CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { cn } from "@/lib/utils"

export interface PageHeaderProps {
  icon: ComponentType<{ className?: string }>
  iconTone?: string
  eyebrow: string
  title: string
  description?: string
  inlineSlot?: ReactNode
  actions?: ReactNode
}

export function PageHeader({
  icon: Icon,
  iconTone = "bg-primary/15 text-primary ring-primary/30",
  eyebrow,
  title,
  description,
  inlineSlot,
  actions,
}: PageHeaderProps) {
  return (
    <div className="flex flex-col gap-3.5 sm:flex-row sm:items-center sm:justify-between">
      <div className="flex min-w-0 flex-col gap-1.5">
        <div className="flex flex-wrap items-center gap-3.5">
          <div className="flex items-center gap-3">
            <div
              className={cn(
                "flex size-10 shrink-0 items-center justify-center rounded-2xl ring-1 backdrop-blur-sm",
                iconTone
              )}
            >
              <Icon className="size-5" />
            </div>
            <div className="flex min-w-0 flex-col leading-tight">
              <span className="text-[11px] font-medium tracking-wider text-muted-foreground uppercase">
                {eyebrow}
              </span>
              <h1 className="truncate text-xl font-semibold tracking-tight sm:text-2xl">
                {title}
              </h1>
            </div>
          </div>
          {inlineSlot}
        </div>
        {description ? (
          <p className="text-xs leading-relaxed text-muted-foreground sm:pl-[52px]">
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
