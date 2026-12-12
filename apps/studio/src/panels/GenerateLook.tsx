// Looks in the Generate tab (model engine stage 3b, Decision 7): the picker above the model's form (None, then every
// look, for any model, with its preview; choosing one chooses its model), and what the chosen look sets, read-only:
// its add-ons, guide pictures, settings and style, with Update when this project uses an older version, the note when
// the model changed since, and Change, which puts it all in the normal fields (a generation without the look).
import { useT, type Messages } from '../i18n'
import { chooseLook, detachLook, inUse, isLook, lookLoras, pictureRoute, refGuideKind, updateLook, type DeletedLook, type Look } from '../looks'
import { usePreview, type InstalledAddon } from './AddonStore'
import { fieldLabel, optionLabel, type ModelInfo } from './GeneratePanel'

/** A look's picture (its preview or a reference), fetched with the API token. A look with no picture shows `text`
 *  (its model's name) in the box instead, never a blank box. */
export function LookPicture({ look, file, alt, className, text }: { look: string; file?: string; alt: string; className: string; text?: string }) {
  const { src, ref } = usePreview(file ? pictureRoute(look, file) : undefined)
  if (!file && text)
    return (
      <span className={`${className} text`} title={text}>
        <span className="thumb-name">{text}</span>
      </span>
    )
  return (
    <span ref={ref} className={`${className}${src ? '' : ' empty'}`}>
      {src && <img src={src} alt={alt} />}
    </span>
  )
}

export function LookPicker({ entries, chosen, models }: { entries: (Look | DeletedLook)[]; chosen: string | null; models: ModelInfo[] }) {
  const m = useT()
  // Each as this project's generations use it (the pinned version's model and preview).
  const looks = entries.filter(isLook).map(inUse)
  const deleted = entries.filter((e) => !isLook(e))
  const modelOf = (l: Look) => models.find((x) => x.id === l.model)
  return (
    <div className="gen-looks">
      <span className="gen-label" aria-hidden="true">
        {m.looks.picker}
      </span>
      <div role="radiogroup" aria-label={m.looks.picker} className="gen-look-list">
        <label className={chosen === null ? 'gen-look on' : 'gen-look'}>
          <input type="radio" name="gen-look" checked={chosen === null} onChange={() => void chooseLook(null, models)} />
          <span className="gen-look-thumb none" aria-hidden="true" />
          <span className="gen-look-name">{m.looks.none}</span>
          <span className="gen-look-sub">{m.looks.noneHint}</span>
        </label>
        {looks.map((l) => {
          const x = modelOf(l)
          return (
            <label key={l.id} className={chosen === l.id ? 'gen-look on' : 'gen-look'} title={l.name}>
              <input type="radio" name="gen-look" checked={chosen === l.id} onChange={() => void chooseLook(l, models)} />
              <LookPicture look={l.id} file={l.preview} alt="" className="gen-look-thumb" text={x?.name ?? l.model} />
              <span className="gen-look-name">{l.name}</span>
              <span className="gen-look-sub">{x?.installed ? x.name : m.looks.modelMissing}</span>
              {l.updateAvailable && <span className="gen-look-badge">{m.looks.updateBadge}</span>}
            </label>
          )
        })}
      </div>
      {deleted.length > 0 && <p className="gen-hint">{m.looks.deletedPins(deleted.map((d) => d.id).join(', '))}</p>}
    </div>
  )
}

/** A setting's value as the form would show it. */
function valueText(model: ModelInfo, id: string, v: unknown, m: Messages): string {
  const i = model.inputs.find((x) => x.id === id)
  if (i?.type === 'choice' && typeof v === 'string') return optionLabel(i, v, m)
  return typeof v === 'string' || typeof v === 'number' || typeof v === 'boolean' ? String(v) : JSON.stringify(v)
}

export function LookSets({ look, model, installed }: { look: Look; model: ModelInfo; installed: InstalledAddon[] }) {
  const m = useT()
  const l = m.looks
  const loras = lookLoras(look, installed)
  const nameOf = (id: string) => installed.find((x) => x.id === id)?.name ?? id
  const settings = Object.entries(look.defaults)
  const label = (id: string) => {
    const i = model.inputs.find((x) => x.id === id)
    return i ? fieldLabel(i, m) : id
  }
  return (
    <section role="region" aria-label={l.sets} className="gen-look-sets">
      <div className="gen-look-head">
        <h3 className="gen-label">{l.sets}</h3>
        <button type="button" onClick={() => void detachLook(look, installed)}>
          {l.change}
        </button>
      </div>
      {look.updateAvailable && look.pin && (
        <div className="gen-look-update">
          <span>{l.updateAvailable(look.version, look.pin.version)}</span>
          <button type="button" onClick={() => void updateLook(look)}>
            {l.update}
          </button>
        </div>
      )}
      {look.familyChanged && <p className="gen-hint gen-look-note">{l.familyChanged}</p>}
      <dl className="recipe-facts">
        {loras.length > 0 && (
          <>
            <dt>{l.addons}</dt>
            <dd className="recipe-pills">
              {loras.map((a) => (
                <span key={a.id} className="recipe-pill">
                  {nameOf(a.id)} <b>{a.strength}</b>
                </span>
              ))}
            </dd>
          </>
        )}
        {look.references.length > 0 && (
          <>
            <dt>{l.guides}</dt>
            <dd>
              <ul className="recipe-list recipe-guides">
                {look.references.map((r) => {
                  const kind = refGuideKind(r)
                  const word = kind ? m.generate.guides.kinds[kind] : r.kind
                  const a = look.addons.find((x) => x.id === r.addon)
                  return (
                    <li key={r.file}>
                      <LookPicture look={look.id} file={r.file} alt={word} className="gen-look-ref" />
                      <span>
                        {word}
                        {a && <span className="muted"> · {l.strength(a.strength)}</span>}
                      </span>
                    </li>
                  )
                })}
              </ul>
            </dd>
          </>
        )}
        {settings.length > 0 && (
          <>
            <dt>{l.settings}</dt>
            <dd className="recipe-pills">
              {settings.map(([k, v]) => (
                <span key={k} className="recipe-pill">
                  {label(k)} <b>{valueText(model, k, v, m)}</b>
                </span>
              ))}
            </dd>
          </>
        )}
        {(look.style.before || look.style.after) && (
          <>
            <dt>{l.style}</dt>
            <dd className="recipe-pills">
              {look.style.before && (
                <span className="recipe-pill">
                  {l.before} <b>{look.style.before}</b>
                </span>
              )}
              {look.style.after && (
                <span className="recipe-pill">
                  {l.after} <b>{look.style.after}</b>
                </span>
              )}
            </dd>
          </>
        )}
      </dl>
      <p className="gen-hint">{l.changeHint}</p>
    </section>
  )
}
