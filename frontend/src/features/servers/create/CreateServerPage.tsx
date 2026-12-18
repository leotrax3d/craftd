import { useEffect, useMemo, useRef, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { ArrowLeft, ArrowRight, Check, ChevronsRight, Circle, Loader2, X } from 'lucide-react'
import type { TFunction } from 'i18next'
import { useTranslation } from 'react-i18next'
import { Link, useNavigate } from 'react-router-dom'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { errorMessage } from '@/features/auth/errors'
import { browserTimeZone } from '@/features/schedules/schedule'
import { formatBytes } from '@/features/files/paths'
import { useServers } from '../api'
import { MEMORY_MAX_MB, MEMORY_MIN_MB, NAME_MAX, PORT_MAX, PORT_MIN } from '../validation'
import { StepAccess } from './StepAccess'
import { StepAutomation } from './StepAutomation'
import { StepBasics } from './StepBasics'
import { StepGameplay } from './StepGameplay'
import { StepResources } from './StepResources'
import { StepSoftware } from './StepSoftware'
import { StepSummary } from './StepSummary'
import { StepWorld } from './StepWorld'
import { randomPreset } from './icons'
import { createServer, type Task, type TaskStatus, tasksFor } from './submit'
import { cn } from '@/lib/utils'
import {
  DESCRIPTION_MAX,
  firstInvalidStep,
  PLAYERS_PER_LIST,
  SEED_MAX,
  STEPS,
  type Problem,
  type Step,
  validateStep,
  defaultState,
  type WizardState,
} from './wizard'

function problemText(t: TFunction, problem: Problem): string {
  return t(`wizard.problems.${problem}`, {
    max: problem === 'description' ? DESCRIPTION_MAX : problem === 'seed' ? SEED_MAX : NAME_MAX,
    players: PLAYERS_PER_LIST,
    portMin: PORT_MIN,
    portMax: PORT_MAX,
    memoryMin: MEMORY_MIN_MB / 1024,
    memoryMax: MEMORY_MAX_MB / 1024,
  })
}

export default function CreateServerPage() {
  const { t } = useTranslation()
  const servers = useServers()
  return (
    <div className="mx-auto flex w-full max-w-3xl flex-col gap-4">
      <Link to="/servers" className="flex w-fit items-center gap-2 text-sm text-muted-foreground hover:text-foreground">
        <ArrowLeft className="size-4" /> {t('pages.servers.title')}
      </Link>
      <h1 className="text-2xl font-semibold tracking-tight">{t('wizard.title')}</h1>
      {servers.data ? (
        <Wizard usedPorts={servers.data.map((s) => s.port)} />
      ) : servers.isError ? (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, servers.error)}</AlertDescription>
        </Alert>
      ) : (
        <p className="text-muted-foreground">{t('auth.loading')}</p>
      )}
    </div>
  )
}

function Indicator(props: { index: number; reached: number; onGo: (i: number) => void }) {
  const { t } = useTranslation()
  const total = STEPS.length
  return (
    <nav aria-label={t('wizard.title')} className="flex flex-col gap-2">
      <div className="flex items-center justify-between text-sm md:hidden">
        <span className="font-medium">{t(`wizard.steps.${STEPS[props.index]}`)}</span>
        <span className="text-muted-foreground">{t('wizard.stepOf', { n: props.index + 1, total })}</span>
      </div>
      <ol className="hidden items-center gap-1 md:flex">
        {STEPS.map((step, i) => {
          const done = i < props.index
          const current = i === props.index
          return (
            <li key={step} className={cn('flex min-w-0 items-center gap-1', current ? 'flex-none' : 'flex-1 last:flex-none')}>
              <button
                type="button"
                disabled={i > props.reached}
                aria-current={current ? 'step' : undefined}
                className={cn(
                  'flex min-w-0 items-center gap-2 rounded-md px-1.5 py-1 text-sm outline-none focus-visible:ring-3 focus-visible:ring-ring/50 disabled:cursor-default',
                  current ? 'font-medium' : 'text-muted-foreground enabled:hover:text-foreground',
                )}
                onClick={() => props.onGo(i)}
              >
                <span
                  className={cn(
                    'grid size-6 shrink-0 place-items-center rounded-full border text-xs',
                    current && 'border-primary bg-primary text-primary-foreground',
                    done && 'border-primary text-primary',
                  )}
                >
                  {done ? <Check className="size-3.5" aria-hidden /> : i + 1}
                </span>
                <span className={cn('truncate', !current && 'sr-only')}>{t(`wizard.steps.${step}`)}</span>
              </button>
              {i < total - 1 && <span className={cn('h-px min-w-2 flex-1', done ? 'bg-primary' : 'bg-border')} aria-hidden />}
            </li>
          )
        })}
      </ol>
      <div
        role="progressbar"
        aria-valuemin={1}
        aria-valuemax={total}
        aria-valuenow={props.index + 1}
        className="h-1 overflow-hidden rounded-full bg-muted md:hidden"
      >
        <div className="h-full bg-primary transition-all" style={{ width: `${((props.index + 1) / total) * 100}%` }} />
      </div>
    </nav>
  )
}

function TaskIcon({ status }: { status: TaskStatus }) {
  if (status === 'active') return <Loader2 className="size-4 animate-spin" aria-hidden />
  if (status === 'done') return <Check className="size-4 text-primary" aria-hidden />
  if (status === 'failed') return <X className="size-4 text-destructive" aria-hidden />
  return <Circle className="size-4 text-muted-foreground" aria-hidden />
}

function Wizard({ usedPorts }: { usedPorts: readonly number[] }) {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [s, setState] = useState<WizardState>(() =>
    defaultState(usedPorts, { kind: 'preset', name: randomPreset() }),
  )
  const [index, setIndex] = useState(0)
  const [reached, setReached] = useState(0)
  const [problem, setProblem] = useState<Problem>()
  const [error, setError] = useState<string>()
  const [tasks, setTasks] = useState<Partial<Record<Task, TaskStatus>>>()
  const [upload, setUpload] = useState(0)
  const [outcome, setOutcome] = useState<{ id: string; failed: Task[] }>()
  const abort = useRef(new AbortController())
  useEffect(() => {
    const controller = abort.current
    return () => controller.abort()
  }, [])

  const ctx = useMemo(() => ({ usedPorts }), [usedPorts])
  const step = STEPS[index]
  const last = index === STEPS.length - 1
  const set = (patch: Partial<WizardState>) => {
    setState((prev) => ({ ...prev, ...patch }))
    setProblem(undefined)
  }
  const go = (i: number) => {
    setIndex(i)
    setReached((r) => Math.max(r, i))
    setProblem(undefined)
    setError(undefined)
    window.scrollTo({ top: 0 })
  }
  const goTo = (target: Step) => go(STEPS.indexOf(target))

  const open = (id: string, autostart: boolean) =>
    navigate(`/servers/${id}`, { state: { onboarding: { autostart, at: Date.now() } } })

  const submit = async () => {
    const invalid = firstInvalidStep(s, ctx)
    if (invalid) {
      go(STEPS.indexOf(invalid.step))
      setProblem(invalid.problem)
      return
    }
    setError(undefined)
    setTasks(Object.fromEntries(tasksFor(s).map((task) => [task, 'pending'])))
    try {
      const result = await createServer(s, {
        timezone: browserTimeZone(),
        texts: [t('schedules.defaults.tenMin'), t('schedules.defaults.oneMin'), t('schedules.defaults.tenSec')],
        signal: abort.current.signal,
        onTask: (task, status) => setTasks((prev) => ({ ...prev, [task]: status })),
        onUpload: setUpload,
      })
      await queryClient.invalidateQueries({ queryKey: ['servers'] })
      if (result.failed.length === 0) open(result.id, s.autostart)
      else setOutcome(result)
    } catch (e) {
      // Nothing was created.
      setTasks(undefined)
      setError(errorMessage(t, e))
    }
  }

  const next = () => {
    if (last) return void submit()
    const p = validateStep(step, s, ctx)
    if (p) return setProblem(p)
    go(index + 1)
  }

  if (tasks) {
    return (
      <Card>
        <CardHeader>
          <CardTitle>{t('wizard.creating')}</CardTitle>
        </CardHeader>
        <CardContent className="flex flex-col gap-4">
          <ul className="flex flex-col gap-3" aria-live="polite">
            {(Object.entries(tasks) as [Task, TaskStatus][]).map(([task, status]) => (
              <li key={task} className="flex items-center gap-3 text-sm">
                <TaskIcon status={status} />
                <span className={status === 'pending' ? 'text-muted-foreground' : undefined}>
                  {t(`wizard.tasks.${task}`)}
                  {task === 'world' && status === 'active' && upload > 0 && upload < 1 && s.worldZip
                    ? ` · ${formatBytes(Math.round(s.worldZip.size * upload))} / ${formatBytes(s.worldZip.size)}`
                    : ''}
                </span>
              </li>
            ))}
          </ul>
          {outcome && (
            <>
              <Alert variant="destructive" role="alert">
                <AlertDescription>
                  {outcome.failed.map((task) => t('wizard.taskFailed', { task: t(`wizard.tasks.${task}`) })).join(' ')}
                </AlertDescription>
              </Alert>
              <Button className="w-fit" onClick={() => open(outcome.id, false)}>
                {t('wizard.open')}
              </Button>
            </>
          )}
        </CardContent>
      </Card>
    )
  }

  const stepProps = { s, set, problem }
  return (
    <form
      noValidate
      className="flex flex-col gap-4"
      onSubmit={(e) => {
        e.preventDefault()
        next()
      }}
    >
      <Indicator index={index} reached={reached} onGo={go} />
      <Card>
        <CardHeader>
          <CardTitle className="text-lg">{t(`wizard.steps.${step}`)}</CardTitle>
        </CardHeader>
        <CardContent className="flex flex-col gap-4">
          {step === 'basics' && <StepBasics {...stepProps} />}
          {step === 'software' && <StepSoftware {...stepProps} />}
          {step === 'world' && <StepWorld {...stepProps} />}
          {step === 'gameplay' && <StepGameplay {...stepProps} />}
          {step === 'access' && <StepAccess {...stepProps} />}
          {step === 'resources' && <StepResources {...stepProps} />}
          {step === 'automation' && <StepAutomation {...stepProps} />}
          {step === 'summary' && <StepSummary {...stepProps} goTo={goTo} />}
          {problem && problem !== 'eula' && (
            <Alert variant="destructive" role="alert">
              <AlertDescription>{problemText(t, problem)}</AlertDescription>
            </Alert>
          )}
          {error && (
            <Alert variant="destructive" role="alert">
              <AlertDescription>{error}</AlertDescription>
            </Alert>
          )}
        </CardContent>
      </Card>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Button type="button" variant="outline" disabled={index === 0} onClick={() => go(index - 1)}>
          <ArrowLeft />
          {t('wizard.back')}
        </Button>
        <div className="flex items-center gap-2">
          {!last && validateStep('basics', s, ctx) === undefined && index > 0 && (
            <Button type="button" variant="ghost" onClick={() => go(STEPS.length - 1)}>
              <ChevronsRight />
              {t('wizard.skip')}
            </Button>
          )}
          <Button type="submit">
            {last ? t('wizard.create') : t('wizard.next')}
            {!last && <ArrowRight />}
          </Button>
        </div>
      </div>
    </form>
  )
}
