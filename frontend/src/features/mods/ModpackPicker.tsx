import { useEffect, useState, type FormEvent } from 'react'
import { Search } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { SearchHit } from '@/api/types/SearchHit'
import type { VersionInfo } from '@/api/types/VersionInfo'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { errorMessage } from '@/features/auth/errors'
import { useModpackSearch, useModpackVersions } from './api'
import { formatCount } from './format'

export interface ModpackChoice {
  project: SearchHit
  version: VersionInfo
}

/** Search Modrinth modpacks and pick one of their versions (create-server dialog). */
export function ModpackPicker(props: { onChange: (choice: ModpackChoice | undefined) => void }) {
  const { t } = useTranslation()
  const [query, setQuery] = useState('')
  const [submitted, setSubmitted] = useState('')
  const [project, setProject] = useState<SearchHit>()
  const [versionId, setVersionId] = useState<string>()
  const search = useModpackSearch(submitted, undefined)
  const versions = useModpackVersions(project?.project_id)

  const versionItems = Object.fromEntries(
    (versions.data ?? []).map((v) => [v.id, `${v.version_number} (${v.game_versions.join(', ')})`]),
  )
  const chosen = versionId !== undefined && versionId in versionItems ? versionId : versions.data?.[0]?.id

  const version = versions.data?.find((v) => v.id === chosen)
  const { onChange } = props
  useEffect(() => {
    onChange(project && version ? { project, version } : undefined)
  }, [project, version, onChange])

  const doSearch = (e: FormEvent) => {
    e.preventDefault()
    e.stopPropagation()
    setSubmitted(query.trim())
  }

  const pick = (hit: SearchHit) => {
    setProject(hit)
    setVersionId(undefined)
  }

  return (
    <div className="flex flex-col gap-3">
      <div className="flex gap-2">
        <Input
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            // Enter searches here; it must not submit the surrounding form.
            if (e.key === 'Enter') doSearch(e)
          }}
          placeholder={t('mods.modpack.placeholder')}
          aria-label={t('mods.modpack.search')}
          maxLength={100}
          autoComplete="off"
        />
        <Button type="button" variant="outline" disabled={search.isFetching} onClick={doSearch}>
          <Search />
          {t('mods.search.submit')}
        </Button>
      </div>
      {search.isError && <p className="text-sm text-destructive">{errorMessage(t, search.error)}</p>}
      {search.data && search.data.hits.length === 0 && (
        <p className="text-sm text-muted-foreground">{t('mods.search.empty')}</p>
      )}
      <ul className="flex max-h-48 flex-col divide-y overflow-y-auto rounded-md border">
        {search.data?.hits.map((hit) => (
          <li key={hit.project_id}>
            <button
              type="button"
              aria-pressed={project?.project_id === hit.project_id}
              onClick={() => pick(hit)}
              className="flex w-full flex-col gap-0.5 px-3 py-2 text-left text-sm hover:bg-muted aria-pressed:bg-muted"
            >
              <span className="font-medium">{hit.title}</span>
              <span className="line-clamp-1 text-xs text-muted-foreground">{hit.description}</span>
              <span className="text-xs text-muted-foreground">
                {t('mods.search.downloads', { count: formatCount(hit.downloads) })}
              </span>
            </button>
          </li>
        ))}
      </ul>
      {project && (
        <div className="flex flex-col gap-2">
          <Label htmlFor="modpack-version">{t('mods.modpack.version', { title: project.title })}</Label>
          {versions.isPending && <p className="text-sm text-muted-foreground">{t('auth.loading')}</p>}
          {versions.isError && <p className="text-sm text-destructive">{errorMessage(t, versions.error)}</p>}
          {versions.data && versions.data.length === 0 && (
            <p className="text-sm text-destructive">{t('mods.modpack.noVersions')}</p>
          )}
          {versions.data && versions.data.length > 0 && chosen !== undefined && (
            <Select
              items={versionItems}
              value={chosen}
              onValueChange={(v) => v && setVersionId(v)}
            >
              <SelectTrigger id="modpack-version" className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {Object.entries(versionItems).map(([id, label]) => (
                  <SelectItem key={id} value={id}>
                    {label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          )}
        </div>
      )}
    </div>
  )
}
