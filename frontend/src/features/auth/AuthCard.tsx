import type { FormEvent, ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import {
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'

/** Centered card layout shared by the login page and the setup wizard. */
export function AuthCard(props: {
  title: string
  description: string
  submitLabel: string
  pending: boolean
  error?: string
  onSubmit: () => void
  children: ReactNode
}) {
  const { t } = useTranslation()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    props.onSubmit()
  }
  return (
    <div className="flex min-h-svh items-center justify-center p-4">
      <Card className="w-full max-w-sm">
        <form onSubmit={submit} noValidate>
          <CardHeader>
            <p className="text-sm font-semibold tracking-tight text-muted-foreground">
              {t('app.name')}
            </p>
            <CardTitle className="text-xl">{props.title}</CardTitle>
            <CardDescription>{props.description}</CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-4 pt-4">
            {props.error && (
              <Alert variant="destructive" role="alert">
                <AlertDescription>{props.error}</AlertDescription>
              </Alert>
            )}
            {props.children}
          </CardContent>
          <CardFooter className="pt-6">
            <Button type="submit" className="w-full" disabled={props.pending}>
              {props.pending ? t('auth.pending') : props.submitLabel}
            </Button>
          </CardFooter>
        </form>
      </Card>
    </div>
  )
}

export function Field(props: {
  id: string
  label: string
  type?: string
  value: string
  onChange: (value: string) => void
  autoComplete: string
  hint?: string
  autoFocus?: boolean
}) {
  return (
    <div className="flex flex-col gap-2">
      <Label htmlFor={props.id}>{props.label}</Label>
      <Input
        id={props.id}
        type={props.type ?? 'text'}
        value={props.value}
        onChange={(e) => props.onChange(e.target.value)}
        autoComplete={props.autoComplete}
        autoFocus={props.autoFocus}
        aria-describedby={props.hint ? `${props.id}-hint` : undefined}
        required
      />
      {props.hint && (
        <p id={`${props.id}-hint`} className="text-xs text-muted-foreground">
          {props.hint}
        </p>
      )}
    </div>
  )
}

export function FullScreenMessage({ children }: { children: ReactNode }) {
  return (
    <div className="flex min-h-svh items-center justify-center p-4 text-muted-foreground">
      {children}
    </div>
  )
}
