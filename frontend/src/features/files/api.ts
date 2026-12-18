import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ApiError, apiFetch } from '@/api/client'
import type { DirListing } from '@/api/types/DirListing'
import type { ErrorResponse } from '@/api/types/ErrorResponse'
import type { FileContent } from '@/api/types/FileContent'
import type { UnzipResult } from '@/api/types/UnzipResult'
import type { UploadResult } from '@/api/types/UploadResult'
import { filesUrl } from './paths'

const filesKey = (id: string) => ['servers', 'files', id] as const

export function useDirListing(id: string, path: string) {
  return useQuery({
    queryKey: [...filesKey(id), 'list', path],
    queryFn: () => apiFetch<DirListing>(filesUrl(id, '', path)),
  })
}

/** Content for the editor; never cached between openings. */
export function useFileContent(id: string, path: string | null) {
  return useQuery({
    queryKey: [...filesKey(id), 'content', path],
    queryFn: () => apiFetch<FileContent>(filesUrl(id, 'content', path ?? '')),
    enabled: path !== null,
    gcTime: 0,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  })
}

/** A mutation that refreshes the listings afterwards. */
function useFilesMutation<V, R = void>(id: string, fn: (vars: V) => Promise<R>) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: fn,
    onSettled: () => queryClient.invalidateQueries({ queryKey: [...filesKey(id), 'list'] }),
  })
}

export function useWriteFile(id: string) {
  return useFilesMutation(id, (body: { path: string; content: string }) =>
    apiFetch<void>(`/api/v1/servers/${id}/files/content`, { method: 'PUT', body }),
  )
}

export function useMkdir(id: string) {
  return useFilesMutation(id, (body: { path: string }) =>
    apiFetch<void>(`/api/v1/servers/${id}/files/mkdir`, { method: 'POST', body }),
  )
}

export function useRename(id: string) {
  return useFilesMutation(id, (body: { from: string; to: string }) =>
    apiFetch<void>(`/api/v1/servers/${id}/files/rename`, { method: 'POST', body }),
  )
}

export function useDeleteFile(id: string) {
  return useFilesMutation(id, (path: string) => apiFetch<void>(filesUrl(id, '', path), { method: 'DELETE' }))
}

export function useUnzip(id: string) {
  return useFilesMutation(id, (body: { path: string }) =>
    apiFetch<UnzipResult>(`/api/v1/servers/${id}/files/unzip`, { method: 'POST', body }),
  )
}

export function useInvalidateFiles(id: string) {
  const queryClient = useQueryClient()
  return () => queryClient.invalidateQueries({ queryKey: [...filesKey(id), 'list'] })
}

/**
 * Uploads one file with progress (fetch has no upload progress, so XHR).
 * `onProgress` gets a fraction from 0 to 1.
 */
export function uploadFile(
  id: string,
  dir: string,
  file: File,
  overwrite: boolean,
  onProgress: (fraction: number) => void,
): Promise<UploadResult> {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest()
    xhr.open('POST', `${filesUrl(id, 'upload', dir)}&overwrite=${overwrite}`)
    xhr.withCredentials = true
    xhr.responseType = 'json'
    xhr.upload.onprogress = (e) => {
      if (e.lengthComputable) onProgress(e.loaded / e.total)
    }
    xhr.onerror = () => reject(new TypeError('network error'))
    xhr.onload = () => {
      const data: unknown = xhr.response
      if (xhr.status >= 200 && xhr.status < 300) {
        resolve(data as UploadResult)
        return
      }
      const err = (data as Partial<ErrorResponse> | null)?.error
      // The body limit answers 413 without a JSON body.
      const fallback = xhr.status === 413 ? 'file_too_large' : 'unknown'
      reject(new ApiError(xhr.status, err?.code ?? fallback, err?.message ?? xhr.statusText))
    }
    const form = new FormData()
    form.append('file', file, file.name)
    xhr.send(form)
  })
}
