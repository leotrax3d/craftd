import { useTranslation } from 'react-i18next'
import { current } from '@/features/settings/releases'

export function Legal() {
  const de = useTranslation().i18n.resolvedLanguage === 'de'
  const tag = /^v\d+\.\d+\.\d+$/.test(current) && current !== 'v0.0.0' ? '/tree/'+current : ''
  const source = import.meta.env.VITE_SOURCE_URL || 'https://github.com/leotrax3d/craftd'+tag
  return <footer className="mx-auto max-w-3xl px-4 py-4 text-center text-xs text-muted-foreground">
    <p>{de ? 'Kein offizielles Minecraft-Produkt. Weder von Mojang noch von Microsoft genehmigt oder mit ihnen verbunden.' :
      'Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.'}</p>
    <div className="mt-2 flex flex-wrap justify-center gap-x-3 gap-y-1 underline">
      <a href={source} rel="noreferrer" target="_blank">{de?'Quellcode':'Source code'}</a>
      <a href="/agpl.txt">AGPL-3.0</a>
      <a href="/backend-notices.txt">Rust</a>
      <a href="/frontend-notices.txt">UI</a>
      <a href="/geist.txt">Geist</a>
      {import.meta.env.VITE_LEGAL_URL && <a href={import.meta.env.VITE_LEGAL_URL} rel="noreferrer">{de?'Impressum & Datenschutz':'Legal & privacy'}</a>}
    </div>
  </footer>
}
