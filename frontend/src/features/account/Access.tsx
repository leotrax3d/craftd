import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { apiFetch } from '@/api/client'
import { Card, CardHeader, CardTitle, CardContent } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'

type Session = {id:number; seen:number; current:boolean; expires:number}
type Keys = {available:boolean; keys:[number,number][]}
const base = '/api/v1/account/'
const date = (seconds:number) => new Date(seconds*1000).toLocaleString()

export default function Access() {
  const { t } = useTranslation()
  const client = useQueryClient()
  const [password,setPassword] = useState('')
  const sessions = useQuery({queryKey:['sessions'],queryFn:()=>apiFetch<Session[]>(base+'sessions'),refetchInterval:30000})
  const keys = useQuery({queryKey:['passkeys'],queryFn:()=>apiFetch<Keys>(base+'passkeys')})
  const action = useMutation({
    mutationFn:async (path:string)=>{
      if(path){
        await apiFetch(base+path,{method:'DELETE'})
      } else {
        const options = await apiFetch<{publicKey:PublicKeyCredentialCreationOptionsJSON}>(base+'passkeys/start',{method:'POST',body:{password}})
        const credential = await navigator.credentials.create({publicKey:PublicKeyCredential.parseCreationOptionsFromJSON(options.publicKey)})
        if(!credential) throw new Error()
        await apiFetch(base+'passkeys/finish',{method:'POST',body:credential})
      }
    },
    onSettled:()=>{
      setPassword('')
      void client.invalidateQueries({queryKey:['passkeys']})
      void client.invalidateQueries({queryKey:['sessions']})
    }
  })
  const supported = window.isSecureContext && typeof PublicKeyCredential !== 'undefined' && !!PublicKeyCredential.parseCreationOptionsFromJSON
  return <>
    <Card>
      <CardHeader><CardTitle>Passkeys</CardTitle></CardHeader>
      <CardContent className="space-y-3">
        {keys.data?.keys.map(([id,at])=><div key={id} className="flex items-center justify-between gap-2">
          <span>Passkey #{id} · {date(at)}</span>
          <Button variant="outline" disabled={action.isPending} onClick={()=>{if(confirm(t('access.removeKey')))action.mutate('passkeys/'+id)}}>{t('access.remove')}</Button>
        </div>)}
        {supported && keys.data?.available ?
          <form className="flex flex-wrap gap-2" onSubmit={e=>{e.preventDefault();action.mutate('')}}>
            <Input required type="password" autoComplete="current-password" aria-label={t('auth.password')} placeholder={t('auth.password')} value={password} onChange={e=>setPassword(e.target.value)}/>
            <Button type="submit" disabled={action.isPending || !password}>{t('access.register')}</Button>
          </form> : <p>{t('access.requirements')}</p>}
      </CardContent>
    </Card>
    <Card>
      <CardHeader><CardTitle>{t('access.sessions')}</CardTitle></CardHeader>
      <CardContent className="space-y-3">
        {sessions.data?.map(s=><div key={s.id} className="flex flex-wrap items-center justify-between gap-2">
          <div><strong>#{s.id} {s.current && t('access.current')}</strong><p>{t('access.seen')} {date(s.seen)}</p>
          <p className="text-muted-foreground">{t('access.expires')} {date(s.expires)}</p></div>
          <Button variant="outline" disabled={action.isPending} onClick={()=>action.mutate('sessions/'+s.id,{onSuccess:()=>{if(s.current)location.assign('/login')}})}>{t('topbar.logout')}</Button>
        </div>)}
      </CardContent>
    </Card>
    {(action.isError || keys.isError || sessions.isError) && <p role="alert">{t('access.failed')}</p>}
  </>
}
