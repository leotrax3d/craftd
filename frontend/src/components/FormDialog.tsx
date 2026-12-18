import type { FormEvent, ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'

/** Dialog with a form; submitting runs `onSubmit`. */
export function FormDialog(props: {
  title: string
  description?: string
  /** Without a submit label the dialog only has a close button. */
  submitLabel?: string
  destructive?: boolean
  pending?: boolean
  error?: string
  onSubmit: () => void
  onClose: () => void
  children?: ReactNode
}) {
  const { t } = useTranslation()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    props.onSubmit()
  }
  return (
    <Dialog open onOpenChange={(open) => !open && props.onClose()}>
      <DialogContent>
        <form onSubmit={submit} noValidate className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>{props.title}</DialogTitle>
            {props.description && <DialogDescription>{props.description}</DialogDescription>}
          </DialogHeader>
          {props.error && (
            <Alert variant="destructive" role="alert">
              <AlertDescription>{props.error}</AlertDescription>
            </Alert>
          )}
          {props.children}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={props.onClose}>
              {props.submitLabel ? t('common.cancel') : t('common.close')}
            </Button>
            {props.submitLabel && (
              <Button
                type="submit"
                variant={props.destructive ? 'destructive' : 'default'}
                disabled={props.pending}
              >
                {props.pending ? t('auth.pending') : props.submitLabel}
              </Button>
            )}
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

