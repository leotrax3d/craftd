import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'
import { useState } from 'react'
import { apiFetch } from '@/api/client'
import { Button } from '@/components/ui/button'
import { Alert, AlertDescription } from '@/components/ui/alert'

type Feed = {used:number;free:number;events:{id:number;name:string;action:string;at:number}[]}
export default function Alerts({user}:{user:number}){
  const {t}=useTranslation()
  const key='craftd.alerts.'+user
  const [seen,setSeen]=useState(()=>Number(localStorage.getItem(key) || 0))
  const {data}=useQuery({queryKey:['alerts',user],queryFn:()=>apiFetch<Feed>('/api/v1/alerts'),refetchInterval:60000})
  if(!data) return null
  const recent=data.events.filter(e=>e.id>seen)
  if(!recent.length && data.used<90)return null
  return <Alert className="mb-4 border-amber-500/60" role="status">
    <AlertDescription className="space-y-2">
      {data.used>=90 && <strong>{t('access.disk',{percent:data.used,free:(data.free/1073741824).toFixed(1)})}</strong>}
      {recent.map(e=><p key={e.id}>{new Date(e.at*1000).toLocaleString()} · {e.name} · {t('access.'+e.action.split('.')[1])}</p>)}
      {!!recent.length && <Button variant="outline" size="sm" onClick={()=>{setSeen(recent[0].id);localStorage.setItem(key,String(recent[0].id))}}>{t('access.read')}</Button>}
    </AlertDescription>
  </Alert>
}
