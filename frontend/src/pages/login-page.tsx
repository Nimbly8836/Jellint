import { useEffect, useState } from "react"
import { useMutation, useQueryClient } from "@tanstack/react-query"
import { AlertCircle, Film, Lock, LogIn, ShieldCheck } from "lucide-react"

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@/components/ui/field"
import { Input } from "@/components/ui/input"
import { api } from "@/lib/api"
import { applyThemePreferences, loadThemePreferences } from "@/lib/theme"

export function LoginPage({ setupRequired }: { setupRequired: boolean }) {
  const queryClient = useQueryClient()
  const [username, setUsername] = useState(setupRequired ? "admin" : "")
  const [password, setPassword] = useState("")
  const [confirmPassword, setConfirmPassword] = useState("")
  const [localError, setLocalError] = useState<string | null>(null)

  useEffect(() => {
    applyThemePreferences(loadThemePreferences())
  }, [])

  useEffect(() => {
    if (setupRequired && !username) {
      setUsername("admin")
    }
  }, [setupRequired, username])

  const submitMutation = useMutation({
    mutationFn: async () => {
      if (setupRequired) {
        return api.authSetup(username.trim(), password)
      }
      return api.authLogin(username.trim(), password)
    },
    onSuccess: async () => {
      setLocalError(null)
      await queryClient.invalidateQueries({ queryKey: ["auth-status"] })
      queryClient.invalidateQueries()
    },
    onError: (err) => {
      setLocalError(err instanceof Error ? err.message : "操作失败，请重试")
    },
  })

  function handleSubmit(e: React.FormEvent) {
    e.preventDefault()
    setLocalError(null)
    const trimmedUser = username.trim()
    if (!trimmedUser) {
      setLocalError("请输入用户名")
      return
    }
    if (setupRequired) {
      if (password.length < 6) {
        setLocalError("管理员密码长度至少需要 6 位")
        return
      }
      if (password !== confirmPassword) {
        setLocalError("两次输入的密码不一致")
        return
      }
    } else if (!password) {
      setLocalError("请输入密码")
      return
    }
    submitMutation.mutate()
  }

  return (
    <div className="relative flex min-h-dvh items-center justify-center overflow-x-clip bg-background px-4 py-10 text-foreground">
      <div
        aria-hidden="true"
        className="jellint-atmosphere pointer-events-none fixed inset-x-0 top-0 h-72 opacity-95"
      />
      <div
        aria-hidden="true"
        className="jellint-starfield pointer-events-none fixed inset-x-0 top-0 h-60 opacity-65"
      />

      <div className="relative z-10 flex w-full max-w-md flex-col gap-6">
        <div className="flex flex-col items-center gap-2 text-center">
          <div className="flex size-12 items-center justify-center rounded-2xl bg-primary/15 text-primary ring-1 ring-primary/30">
            <Film className="size-6" />
          </div>
          <div className="flex flex-col gap-0.5">
            <h1 className="text-2xl font-semibold tracking-tight">
              Jell<span className="text-primary">int</span>
            </h1>
            <p className="text-xs text-muted-foreground">
              {setupRequired
                ? "首次访问 · 请创建本地管理员账号"
                : "媒体库与智能字幕控制台"}
            </p>
          </div>
        </div>

        <Card className="border-border/80 bg-card shadow-lg">
          <CardHeader>
            <CardTitle className="flex items-center gap-2 text-base">
              {setupRequired ? (
                <ShieldCheck className="size-4 text-primary" />
              ) : (
                <Lock className="size-4 text-primary" />
              )}
              <span>{setupRequired ? "初始化管理员账号" : "账号密码登录"}</span>
            </CardTitle>
            <CardDescription>
              {setupRequired
                ? "密码采用 PBKDF2-HMAC-SHA256 加盐存储，登录态通过 HttpOnly Cookie 保护 30 天。"
                : "请输入管理员用户名和密码以访问 Jellint。"}
            </CardDescription>
          </CardHeader>
          <CardContent>
            <form onSubmit={handleSubmit} className="flex flex-col gap-4">
              {localError && (
                <Alert variant="destructive">
                  <AlertCircle className="size-4" />
                  <AlertTitle>{setupRequired ? "初始化失败" : "登录失败"}</AlertTitle>
                  <AlertDescription>{localError}</AlertDescription>
                </Alert>
              )}

              <FieldGroup>
                <Field>
                  <FieldLabel htmlFor="auth-username">用户名</FieldLabel>
                  <Input
                    id="auth-username"
                    autoComplete="username"
                    autoFocus
                    placeholder="admin"
                    value={username}
                    onChange={(e) => setUsername(e.target.value)}
                  />
                </Field>

                <Field>
                  <FieldLabel htmlFor="auth-password">密码</FieldLabel>
                  <Input
                    id="auth-password"
                    type="password"
                    autoComplete={setupRequired ? "new-password" : "current-password"}
                    placeholder={setupRequired ? "至少 6 位字符" : "输入管理员密码"}
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                  />
                  {setupRequired && (
                    <FieldDescription>
                      创建后可在侧边栏底部随时修改密码或退出登录。
                    </FieldDescription>
                  )}
                </Field>

                {setupRequired && (
                  <Field>
                    <FieldLabel htmlFor="auth-confirm">确认密码</FieldLabel>
                    <Input
                      id="auth-confirm"
                      type="password"
                      autoComplete="new-password"
                      placeholder="再次输入密码"
                      value={confirmPassword}
                      onChange={(e) => setConfirmPassword(e.target.value)}
                    />
                  </Field>
                )}
              </FieldGroup>

              <Button
                type="submit"
                className="w-full"
                disabled={submitMutation.isPending}
              >
                {setupRequired ? (
                  <ShieldCheck data-icon="inline-start" />
                ) : (
                  <LogIn data-icon="inline-start" />
                )}
                {submitMutation.isPending
                  ? setupRequired
                    ? "正在创建账号..."
                    : "正在登录..."
                  : setupRequired
                    ? "创建管理员并登录"
                    : "登录"}
              </Button>
            </form>
          </CardContent>
        </Card>
      </div>
    </div>
  )
}
