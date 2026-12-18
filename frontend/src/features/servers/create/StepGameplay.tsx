import { useTranslation } from 'react-i18next'
import { NumberField } from '../NumberField'
import { type StepProps, CheckField, SelectField } from './fields'
import {
  DIFFICULTIES,
  DISTANCE_RANGE,
  GAMEMODES,
  MAX_PLAYERS_RANGE,
  SPAWN_PROTECTION_RANGE,
} from './wizard'

export function StepGameplay({ s, set, problem }: StepProps) {
  const { t } = useTranslation()
  const modes = Object.fromEntries(GAMEMODES.map((x) => [x, t(`wizard.gameplay.modes.${x}`)]))
  const difficulties = Object.fromEntries(DIFFICULTIES.map((x) => [x, t(`wizard.gameplay.difficulties.${x}`)]))
  return (
    <div className="flex flex-col gap-5">
      <div className="grid gap-4 sm:grid-cols-2">
        <SelectField
          id="wizard-gamemode"
          label={t('wizard.gameplay.gamemode')}
          value={s.gamemode}
          items={modes}
          onChange={(gamemode) => set({ gamemode: gamemode as typeof s.gamemode })}
        />
        <SelectField
          id="wizard-difficulty"
          label={t('wizard.gameplay.difficulty')}
          // Hardcore is always hard.
          value={s.hardcore ? 'hard' : s.difficulty}
          items={difficulties}
          disabled={s.hardcore}
          onChange={(difficulty) => set({ difficulty: difficulty as typeof s.difficulty })}
        />
      </div>
      <div className="grid gap-3 sm:grid-cols-2">
        <CheckField label={t('wizard.gameplay.hardcore')} checked={s.hardcore} onChange={(hardcore) => set({ hardcore })} />
        <CheckField label={t('wizard.gameplay.pvp')} checked={s.pvp} onChange={(pvp) => set({ pvp })} />
        <CheckField
          label={t('wizard.gameplay.commandBlocks')}
          checked={s.commandBlocks}
          onChange={(commandBlocks) => set({ commandBlocks })}
        />
        <CheckField
          label={t('wizard.gameplay.allowFlight')}
          checked={s.allowFlight}
          onChange={(allowFlight) => set({ allowFlight })}
        />
      </div>
      <div className="grid gap-4 sm:grid-cols-2">
        <NumberField
          id="wizard-max-players"
          label={t('wizard.gameplay.maxPlayers')}
          value={s.maxPlayers}
          onChange={(maxPlayers) => set({ maxPlayers })}
          min={MAX_PLAYERS_RANGE[0]}
          max={MAX_PLAYERS_RANGE[1]}
          step={1}
          invalid={problem === 'maxPlayers'}
        />
        <NumberField
          id="wizard-spawn"
          label={t('wizard.gameplay.spawnProtection')}
          value={s.spawnProtection}
          onChange={(spawnProtection) => set({ spawnProtection })}
          min={SPAWN_PROTECTION_RANGE[0]}
          max={SPAWN_PROTECTION_RANGE[1]}
          step={1}
          invalid={problem === 'spawnProtection'}
        />
        <NumberField
          id="wizard-view"
          label={t('wizard.gameplay.viewDistance')}
          value={s.viewDistance}
          onChange={(viewDistance) => set({ viewDistance })}
          min={DISTANCE_RANGE[0]}
          max={DISTANCE_RANGE[1]}
          step={1}
          invalid={problem === 'viewDistance'}
        />
        <NumberField
          id="wizard-simulation"
          label={t('wizard.gameplay.simulationDistance')}
          value={s.simulationDistance}
          onChange={(simulationDistance) => set({ simulationDistance })}
          min={DISTANCE_RANGE[0]}
          max={DISTANCE_RANGE[1]}
          step={1}
          invalid={problem === 'simulationDistance'}
        />
      </div>
    </div>
  )
}
