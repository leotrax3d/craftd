import { useState, type KeyboardEvent } from 'react'
import { Loader2, Plus, X } from 'lucide-react'
import { useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { errorMessage } from '@/features/auth/errors'
import { isValidPlayerName } from '@/features/players/validation'
import { lookupPlayer } from '../api'
import { type StepProps, CheckField } from './fields'
import { PLAYERS_PER_LIST } from './wizard'

/** Names as chips. With `verify`, each name is looked up at Mojang before it is added. */
function PlayerList(props: {
  id: string
  label: string
  names: string[]
  onChange: (names: string[]) => void
  verify: boolean
  hint?: string
}) {
  const { t } = useTranslation()
  const queryClient = useQueryClient()
  const [text, setText] = useState('')
  const [error, setError] = useState<string>()
  const [busy, setBusy] = useState(false)

  const add = async () => {
    const name = text.trim()
    if (!name || busy) return
    if (!isValidPlayerName(name)) return setError(t('wizard.problems.playerName'))
    if (props.names.some((n) => n.toLowerCase() === name.toLowerCase())) return setText('')
    if (props.names.length >= PLAYERS_PER_LIST) {
      return setError(t('wizard.problems.tooManyPlayers', { max: PLAYERS_PER_LIST }))
    }
    let final = name
    if (props.verify) {
      setBusy(true)
      try {
        const profile = await queryClient.fetchQuery({
          queryKey: ['minecraft', 'player', name.toLowerCase()],
          queryFn: () => lookupPlayer(name),
          staleTime: 60 * 60 * 1000,
        })
        final = profile.name
      } catch (e) {
        setBusy(false)
        return setError(errorMessage(t, e))
      }
      setBusy(false)
    }
    props.onChange([...props.names, final])
    setText('')
    setError(undefined)
  }

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === 'Enter') {
      e.preventDefault()
      void add()
    }
  }

  return (
    <div className="flex flex-col gap-2">
      <Label htmlFor={props.id}>{props.label}</Label>
      <div className="flex gap-2">
        <Input
          id={props.id}
          className="h-10"
          value={text}
          onChange={(e) => {
            setText(e.target.value)
            setError(undefined)
          }}
          onKeyDown={onKeyDown}
          placeholder={t('wizard.access.playerPlaceholder')}
          autoComplete="off"
          maxLength={16}
          aria-invalid={error ? true : undefined}
        />
        <Button type="button" variant="outline" className="h-10" disabled={busy || !text.trim()} onClick={() => void add()}>
          {busy ? <Loader2 className="animate-spin" /> : <Plus />}
          {t('wizard.access.add')}
        </Button>
      </div>
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
      {props.hint && <p className="text-xs text-muted-foreground">{props.hint}</p>}
      {props.names.length > 0 && (
        <ul className="flex flex-wrap gap-1.5">
          {props.names.map((name) => (
            <li key={name} className="flex items-center gap-1 rounded-full border bg-muted/40 py-0.5 pr-1 pl-3 text-sm">
              {name}
              <button
                type="button"
                className="grid size-6 place-items-center rounded-full text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
                aria-label={t('wizard.access.remove', { name })}
                onClick={() => props.onChange(props.names.filter((n) => n !== name))}
              >
                <X className="size-3.5" aria-hidden />
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

export function StepAccess({ s, set }: StepProps) {
  const { t } = useTranslation()
  return (
    <div className="flex flex-col gap-5">
      <div className="grid gap-3 sm:grid-cols-2">
        <CheckField
          label={t('wizard.access.onlineMode')}
          hint={t('wizard.access.onlineModeHint')}
          checked={s.onlineMode}
          onChange={(onlineMode) => set({ onlineMode })}
        />
        <CheckField
          label={t('wizard.access.whitelist')}
          checked={s.whitelist}
          onChange={(whitelist) => set({ whitelist })}
        />
      </div>
      <PlayerList
        id="wizard-ops"
        label={t('wizard.access.ops')}
        names={s.ops}
        onChange={(ops) => set({ ops })}
        verify={s.onlineMode}
        hint={s.whitelist ? t('wizard.access.opsWhitelisted') : undefined}
      />
      {s.whitelist && (
        <PlayerList
          id="wizard-whitelist"
          label={t('wizard.access.whitelistPlayers')}
          names={s.whitelistPlayers}
          onChange={(whitelistPlayers) => set({ whitelistPlayers })}
          verify={s.onlineMode}
        />
      )}
    </div>
  )
}
