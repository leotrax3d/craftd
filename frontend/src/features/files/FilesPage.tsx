import { lazy, Suspense, useRef, useState, type DragEvent } from 'react'
import {
  ArrowLeft,
  Download,
  File as FileIcon,
  FilePlus,
  Folder,
  FolderArchive,
  FolderPlus,
  HardDrive,
  Link2,
  MoreHorizontal,
  Pencil,
  RefreshCw,
  Save,
  TextCursorInput,
  Trash2,
  Upload,
  X,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link, useParams, useSearchParams } from 'react-router-dom'
import type { FileEntry } from '@/api/types/FileEntry'
import { FormDialog } from '@/components/FormDialog'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent } from '@/components/ui/card'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { errorMessage } from '@/features/auth/errors'
import { useServers, useServersLive } from '@/features/servers/api'
import { StatusBadge } from '@/features/servers/StatusBadge'
import {
  uploadFile,
  useDeleteFile,
  useDirListing,
  useFileContent,
  useInvalidateFiles,
  useMkdir,
  useRename,
  useUnzip,
  useWriteFile,
} from './api'
import {
  baseName,
  breadcrumbs,
  editorLanguage,
  filesUrl,
  formatBytes,
  isValidName,
  isZip,
  joinPath,
  parentPath,
} from './paths'

/** CodeMirror is only loaded when a file is opened. */
const CodeEditor = lazy(() => import('./CodeEditor'))

type Dialog =
  | { kind: 'mkdir' | 'newFile' }
  | { kind: 'rename' | 'delete' | 'unzip'; entry: FileEntry }

interface UploadItem {
  key: number
  name: string
  progress: number
  error?: string
  done?: boolean
}

export default function FilesPage() {
  const { id = '' } = useParams()
  return <Files key={id} id={id} />
}

function Files({ id }: { id: string }) {
  const { t } = useTranslation()
  const servers = useServers()
  const live = useServersLive()
  const [params, setParams] = useSearchParams()
  const dir = params.get('path') ?? ''
  const editing = params.get('edit')
  const server = servers.data?.find((s) => s.id === id)
  const status = live.data?.find((l) => l.id === id)?.status ?? server?.status

  const navigate = (path: string) => setParams(path ? { path } : {})
  const openEditor = (path: string) => setParams({ path: parentPath(path), edit: path })
  const closeEditor = () => navigate(dir)

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="ghost" size="icon" render={<Link to="/servers" />} aria-label={t('files.back')}>
          <ArrowLeft />
        </Button>
        <h1 className="truncate text-2xl font-semibold tracking-tight">
          {t('files.title', { name: server?.name ?? '' })}
        </h1>
        {status && <StatusBadge status={status} />}
      </div>
      {editing !== null ? (
        <Editor key={editing} id={id} path={editing} onClose={closeEditor} />
      ) : (
        <Browser id={id} dir={dir} onNavigate={navigate} onEdit={openEditor} />
      )}
    </div>
  )
}

function Breadcrumbs({ dir, onNavigate }: { dir: string; onNavigate: (path: string) => void }) {
  const { t } = useTranslation()
  return (
    <nav aria-label={t('files.breadcrumbs')} className="flex min-w-0 flex-wrap items-center gap-1 text-sm">
      <Button variant="ghost" size="sm" onClick={() => onNavigate('')}>
        <HardDrive />
        {t('files.root')}
      </Button>
      {breadcrumbs(dir).map((c) => (
        <span key={c.path} className="flex items-center gap-1">
          <span className="text-muted-foreground">/</span>
          <Button variant="ghost" size="sm" onClick={() => onNavigate(c.path)} className="max-w-48 truncate">
            {c.name}
          </Button>
        </span>
      ))}
    </nav>
  )
}

function Browser(props: {
  id: string
  dir: string
  onNavigate: (path: string) => void
  onEdit: (path: string) => void
}) {
  const { id, dir, onNavigate, onEdit } = props
  const { t } = useTranslation()
  const listing = useDirListing(id, dir)
  const refresh = useInvalidateFiles(id)
  const [dialog, setDialog] = useState<Dialog | null>(null)
  const [uploads, setUploads] = useState<UploadItem[]>([])
  const [dragging, setDragging] = useState(false)
  const [notice, setNotice] = useState<string | null>(null)
  const fileInput = useRef<HTMLInputElement>(null)
  const nextKey = useRef(0)
  const data = listing.data

  const startUploads = async (files: File[]) => {
    const max = data?.max_upload_bytes ?? Infinity
    for (const file of files) {
      const key = nextKey.current++
      const item: UploadItem = { key, name: file.name, progress: 0 }
      const update = (patch: Partial<UploadItem>) =>
        setUploads((list) => list.map((u) => (u.key === key ? { ...u, ...patch } : u)))
      setUploads((list) => [...list, item])
      if (file.size > max) {
        update({ error: t('errors.file_too_large') })
        continue
      }
      if (!isValidName(file.name)) {
        update({ error: t('errors.invalid_file_name') })
        continue
      }
      const exists = data?.entries.some((e) => e.name === file.name) ?? false
      if (exists && !window.confirm(t('files.upload.overwrite', { name: file.name }))) {
        update({ error: t('errors.file_exists') })
        continue
      }
      try {
        await uploadFile(id, dir, file, exists, (progress) => update({ progress }))
        update({ progress: 1, done: true })
      } catch (e) {
        update({ error: errorMessage(t, e) })
      }
      void refresh()
    }
  }

  const onDrop = (e: DragEvent) => {
    e.preventDefault()
    setDragging(false)
    void startUploads(Array.from(e.dataTransfer.files))
  }

  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Breadcrumbs dir={dir} onNavigate={onNavigate} />
        <div className="flex flex-wrap gap-2">
          <Button variant="outline" size="sm" onClick={() => void refresh()} aria-label={t('files.refresh')}>
            <RefreshCw />
          </Button>
          <Button variant="outline" size="sm" onClick={() => setDialog({ kind: 'newFile' })}>
            <FilePlus />
            {t('files.newFile.action')}
          </Button>
          <Button variant="outline" size="sm" onClick={() => setDialog({ kind: 'mkdir' })}>
            <FolderPlus />
            {t('files.mkdir.action')}
          </Button>
          <Button size="sm" onClick={() => fileInput.current?.click()}>
            <Upload />
            {t('files.upload.action')}
          </Button>
          <input
            ref={fileInput}
            type="file"
            multiple
            hidden
            onChange={(e) => {
              void startUploads(Array.from(e.target.files ?? []))
              e.target.value = ''
            }}
          />
        </div>
      </div>

      {listing.error && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, listing.error)}</AlertDescription>
        </Alert>
      )}
      {notice && (
        <Alert>
          <AlertDescription className="flex items-center justify-between gap-2">
            {notice}
            <Button variant="ghost" size="icon-sm" onClick={() => setNotice(null)} aria-label={t('common.close')}>
              <X />
            </Button>
          </AlertDescription>
        </Alert>
      )}
      {uploads.length > 0 && (
        <UploadList uploads={uploads} onClear={() => setUploads((l) => l.filter((u) => !u.done && !u.error && u.progress < 1))} />
      )}

      <Card
        onDragOver={(e) => {
          e.preventDefault()
          setDragging(true)
        }}
        onDragLeave={() => setDragging(false)}
        onDrop={onDrop}
        className={dragging ? 'ring-2 ring-primary' : undefined}
      >
        <CardContent>
          {listing.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}
          {data && data.entries.length === 0 && (
            <p className="py-6 text-center text-muted-foreground">{t('files.empty')}</p>
          )}
          {data && data.entries.length > 0 && (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>{t('files.name')}</TableHead>
                  <TableHead className="hidden w-28 text-right sm:table-cell">{t('files.size')}</TableHead>
                  <TableHead className="hidden w-48 md:table-cell">{t('files.modified')}</TableHead>
                  <TableHead className="w-10">
                    <span className="sr-only">{t('files.actions')}</span>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {data.entries.map((entry) => (
                  <EntryRow
                    key={entry.name}
                    id={id}
                    dir={dir}
                    entry={entry}
                    onOpen={() =>
                      entry.kind === 'dir'
                        ? onNavigate(joinPath(dir, entry.name))
                        : entry.kind === 'file' && onEdit(joinPath(dir, entry.name))
                    }
                    onEdit={() => onEdit(joinPath(dir, entry.name))}
                    onDialog={setDialog}
                  />
                ))}
              </TableBody>
            </Table>
          )}
          {data?.truncated && <p className="pt-2 text-sm text-muted-foreground">{t('files.truncated')}</p>}
          <p className="pt-3 text-xs text-muted-foreground">
            {t('files.dropHint', { size: formatBytes(data?.max_upload_bytes ?? 0) })}
          </p>
        </CardContent>
      </Card>

      {dialog && (
        <ActionDialog
          id={id}
          dir={dir}
          dialog={dialog}
          onClose={() => setDialog(null)}
          onDone={(message) => {
            setDialog(null)
            if (message) setNotice(message)
          }}
          onEdit={onEdit}
        />
      )}
    </>
  )
}

function UploadList({ uploads, onClear }: { uploads: UploadItem[]; onClear: () => void }) {
  const { t } = useTranslation()
  return (
    <Card size="sm">
      <CardContent className="flex flex-col gap-2">
        <div className="flex items-center justify-between">
          <span className="text-sm font-medium">{t('files.upload.title')}</span>
          <Button variant="ghost" size="sm" onClick={onClear}>
            {t('files.upload.clear')}
          </Button>
        </div>
        {uploads.map((u) => (
          <div key={u.key} className="flex flex-col gap-1 text-sm">
            <div className="flex justify-between gap-2">
              <span className="truncate">{u.name}</span>
              <span className={u.error ? 'text-destructive' : 'text-muted-foreground'}>
                {u.error ?? (u.done ? t('files.upload.done') : `${Math.round(u.progress * 100)} %`)}
              </span>
            </div>
            {!u.error && (
              <div
                className="h-1.5 overflow-hidden rounded-full bg-muted"
                role="progressbar"
                aria-label={u.name}
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={Math.round(u.progress * 100)}
              >
                <div className="h-full bg-primary transition-all" style={{ width: `${u.progress * 100}%` }} />
              </div>
            )}
          </div>
        ))}
      </CardContent>
    </Card>
  )
}

function EntryRow(props: {
  id: string
  dir: string
  entry: FileEntry
  onOpen: () => void
  onEdit: () => void
  onDialog: (d: Dialog) => void
}) {
  const { id, dir, entry, onOpen, onEdit, onDialog } = props
  const { t } = useTranslation()
  const Icon = entry.kind === 'dir' ? Folder : entry.kind === 'symlink' ? Link2 : isZip(entry.name) ? FolderArchive : FileIcon
  const path = joinPath(dir, entry.name)
  const isFile = entry.kind === 'file'
  return (
    <TableRow>
      <TableCell className="max-w-0">
        <button
          type="button"
          onClick={onOpen}
          disabled={entry.kind === 'symlink' || entry.kind === 'other'}
          className="flex w-full min-w-0 items-center gap-2 text-left hover:underline disabled:no-underline"
        >
          <Icon className="size-4 shrink-0 text-muted-foreground" />
          <span className="truncate">{entry.name}</span>
          {entry.kind === 'symlink' && (
            <Badge variant="outline" title={t('files.symlinkHint')}>
              {t('files.symlink')}
            </Badge>
          )}
        </button>
      </TableCell>
      <TableCell className="hidden text-right text-muted-foreground sm:table-cell">
        {isFile ? formatBytes(entry.size) : ''}
      </TableCell>
      <TableCell className="hidden text-muted-foreground md:table-cell">
        {new Date(entry.modified * 1000).toLocaleString()}
      </TableCell>
      <TableCell>
        <DropdownMenu>
          <DropdownMenuTrigger
            render={
              <Button variant="ghost" size="icon-sm" aria-label={t('files.menu', { name: entry.name })}>
                <MoreHorizontal />
              </Button>
            }
          />
          <DropdownMenuContent align="end">
            {isFile && (
              <>
                <DropdownMenuItem onClick={onEdit}>
                  <Pencil />
                  {t('files.edit')}
                </DropdownMenuItem>
                <DropdownMenuItem onClick={() => window.location.assign(filesUrl(id, 'download', path))}>
                  <Download />
                  {t('files.download')}
                </DropdownMenuItem>
              </>
            )}
            {isFile && isZip(entry.name) && (
              <DropdownMenuItem onClick={() => onDialog({ kind: 'unzip', entry })}>
                <FolderArchive />
                {t('files.unzip.action')}
              </DropdownMenuItem>
            )}
            <DropdownMenuItem onClick={() => onDialog({ kind: 'rename', entry })}>
              <TextCursorInput />
              {t('files.rename.action')}
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem variant="destructive" onClick={() => onDialog({ kind: 'delete', entry })}>
              <Trash2 />
              {t('files.delete.action')}
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </TableCell>
    </TableRow>
  )
}

function ActionDialog(props: {
  id: string
  dir: string
  dialog: Dialog
  onClose: () => void
  onDone: (message?: string) => void
  onEdit: (path: string) => void
}) {
  const { id, dir, dialog, onClose, onDone, onEdit } = props
  const { t } = useTranslation()
  const mkdir = useMkdir(id)
  const write = useWriteFile(id)
  const rename = useRename(id)
  const remove = useDeleteFile(id)
  const unzip = useUnzip(id)
  const initial = dialog.kind === 'rename' ? dialog.entry.name : ''
  const [name, setName] = useState(initial)
  const [touched, setTouched] = useState(false)
  const nameError = touched && !isValidName(name.trim()) ? t('files.invalidName') : undefined

  const withName = (run: (path: string) => void) => () => {
    setTouched(true)
    const n = name.trim()
    if (isValidName(n)) run(joinPath(dir, n))
  }

  const nameField = (
    <div className="flex flex-col gap-2">
      <Label htmlFor="file-name">{t('files.name')}</Label>
      <Input
        id="file-name"
        autoFocus
        value={name}
        maxLength={255}
        aria-invalid={nameError !== undefined}
        onChange={(e) => setName(e.target.value)}
      />
      {nameError && <p className="text-sm text-destructive">{nameError}</p>}
    </div>
  )

  switch (dialog.kind) {
    case 'mkdir':
      return (
        <FormDialog
          title={t('files.mkdir.title')}
          description={t('files.mkdir.description')}
          submitLabel={t('files.mkdir.submit')}
          pending={mkdir.isPending}
          error={mkdir.isError ? errorMessage(t, mkdir.error) : undefined}
          onSubmit={withName((path) => mkdir.mutate({ path }, { onSuccess: () => onDone() }))}
          onClose={onClose}
        >
          {nameField}
        </FormDialog>
      )
    case 'newFile':
      return (
        <FormDialog
          title={t('files.newFile.title')}
          description={t('files.newFile.description')}
          submitLabel={t('files.newFile.submit')}
          pending={write.isPending}
          error={write.isError ? errorMessage(t, write.error) : undefined}
          onSubmit={withName((path) =>
            write.mutate(
              { path, content: '' },
              {
                onSuccess: () => {
                  onDone()
                  onEdit(path)
                },
              },
            ),
          )}
          onClose={onClose}
        >
          {nameField}
        </FormDialog>
      )
    case 'rename':
      return (
        <FormDialog
          title={t('files.rename.title', { name: dialog.entry.name })}
          description={t('files.rename.description')}
          submitLabel={t('files.rename.submit')}
          pending={rename.isPending}
          error={rename.isError ? errorMessage(t, rename.error) : undefined}
          onSubmit={withName((to) =>
            to === joinPath(dir, dialog.entry.name)
              ? onClose()
              : rename.mutate({ from: joinPath(dir, dialog.entry.name), to }, { onSuccess: () => onDone() }),
          )}
          onClose={onClose}
        >
          {nameField}
        </FormDialog>
      )
    case 'delete':
      return (
        <FormDialog
          title={t('files.delete.title', { name: dialog.entry.name })}
          description={t(dialog.entry.kind === 'dir' ? 'files.delete.dirDescription' : 'files.delete.description')}
          submitLabel={t('files.delete.action')}
          destructive
          pending={remove.isPending}
          error={remove.isError ? errorMessage(t, remove.error) : undefined}
          onSubmit={() => remove.mutate(joinPath(dir, dialog.entry.name), { onSuccess: () => onDone() })}
          onClose={onClose}
        />
      )
    case 'unzip':
      return (
        <FormDialog
          title={t('files.unzip.title', { name: dialog.entry.name })}
          description={t('files.unzip.description')}
          submitLabel={t('files.unzip.action')}
          pending={unzip.isPending}
          error={unzip.isError ? errorMessage(t, unzip.error) : undefined}
          onSubmit={() =>
            unzip.mutate(
              { path: joinPath(dir, dialog.entry.name) },
              { onSuccess: (r) => onDone(t('files.unzip.done', { count: r.files })) },
            )
          }
          onClose={onClose}
        />
      )
  }
}

/** Files craftd partly manages; shown with a hint in the editor. */
const MANAGED_FILES = ['server.properties']

function Editor({ id, path, onClose }: { id: string; path: string; onClose: () => void }) {
  const { t } = useTranslation()
  const content = useFileContent(id, path)
  const save = useWriteFile(id)
  const [text, setText] = useState<string | null>(null)
  const [savedText, setSavedText] = useState<string | null>(null)
  const original = savedText ?? content.data?.content
  const current = text ?? original
  const dirty = current !== undefined && current !== original
  const name = baseName(path)

  const doSave = () => {
    if (current === undefined || save.isPending) return
    save.mutate({ path, content: current }, { onSuccess: () => setSavedText(current) })
  }
  const close = () => {
    if (!dirty || window.confirm(t('files.editor.discard'))) onClose()
  }

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="min-w-0 truncate font-mono text-sm">{path}</span>
        <div className="flex gap-2">
          <Button variant="outline" size="sm" onClick={close}>
            <X />
            {t('common.close')}
          </Button>
          <Button size="sm" onClick={doSave} disabled={!dirty || save.isPending}>
            <Save />
            {save.isPending ? t('auth.pending') : t('files.editor.save')}
          </Button>
        </div>
      </div>
      {MANAGED_FILES.includes(path) && (
        <Alert>
          <AlertDescription>
            {t('files.editor.managedHint')}{' '}
            <Link to={`/servers/${id}/settings`} className="underline">
              {t('files.editor.settingsLink')}
            </Link>
          </AlertDescription>
        </Alert>
      )}
      {(content.error ?? save.error) && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{errorMessage(t, content.error ?? save.error)}</AlertDescription>
        </Alert>
      )}
      {save.isSuccess && !dirty && <p className="text-sm text-muted-foreground">{t('files.editor.saved')}</p>}
      {content.isPending && <p className="text-muted-foreground">{t('auth.loading')}</p>}
      {content.data && (
        <Suspense fallback={<p className="text-muted-foreground">{t('auth.loading')}</p>}>
          <CodeEditor
            value={content.data.content}
            language={editorLanguage(name)}
            label={t('files.editor.label', { name })}
            onChange={setText}
            onSave={doSave}
          />
        </Suspense>
      )}
    </div>
  )
}
