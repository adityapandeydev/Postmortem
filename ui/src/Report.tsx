import { useEffect, useRef, useState } from 'react'
import { ArrowUpRight, X } from 'lucide-react'
import './report.css'

type Game = {
  id: number
  white: string
  black: string
  color: string
  control: string
  opening: string
  result: string
  date: string
  errors: number
}
type Finding = {
  name: string
  category: string
  games: number
  hits: number
  strong: boolean
  sentence: string
  rate: number
  comparison: number
  loss: number
  trend: string
  mine: number[]
  others: number[]
}
type Evidence = {
  game: number
  mine: boolean
  move: {
    ply: number
    color: string
    number: number
    san: string
    kind: string
    severity: string
    loss: number
    phase: string
    ending?: string
    state: string
    best: string
    start: number | null
    left: number | null
    spent: number | null
  }
}
type Results = {
  games: Game[]
  evidence: Evidence[]
  groups: Finding[]
  top: number[]
  minimum: number
  hits: number
  total: number
  opponents: number
  controls: string[]
  winning: number
  notWon: number
}
const defaults = { from: '', to: '', control: '', color: '' }
type Jump = (id: number, ply: number, title: string) => void

function seconds(ms: number | null) {
  return ms === null ? '—' : (ms / 1000).toLocaleString() + 's'
}

function Positions({
  data,
  group,
  close,
  jump,
}: {
  data: Results
  group: Finding
  close: () => void
  jump: Jump
}) {
  const ref = useRef<HTMLDialogElement>(null)
  const [mine, select] = useState(group.mine.length > 0)
  const [count, more] = useState(40)
  useEffect(() => {
    ref.current?.showModal()
  }, [])
  const ids = mine ? group.mine : group.others
  return (
    <dialog className="positions" aria-label="Supporting positions" ref={ref} onCancel={close}>
      <div className="tools">
        <h2>{group.name}</h2>
        <button aria-label="Close positions" onClick={close}>
          <X />
        </button>
      </div>
      <div className="pick">
        {[true, false].map((side) => {
          const rate = side ? group.rate : group.comparison
          return (
            <button key={String(side)} aria-pressed={side === mine} onClick={() => select(side)}>
              <b>
                {side ? 'You' : 'Opponents'} · {side ? group.mine.length : group.others.length}
              </b>
              <span>{rate.toFixed(2)} errors / game</span>
              <i
                aria-hidden
                style={{ width: (100 * rate) / (Math.max(group.rate, group.comparison) || 1) + '%' }}
              />
            </button>
          )
        })}
      </div>
      <p>
        {group.hits} of {group.games} relevant games had at least one matching error by you.
      </p>
      <p>
        {ids.length
          ? 'Select a move to replay the position just before it.'
          : 'No matching errors in these games.'}
      </p>
      {ids
        .slice()
        .reverse()
        .slice(0, count)
        .map((id) => {
          const { game, move: m } = data.evidence[id]
          const g = data.games[game]
          const move = m.number + (m.color === 'white' ? '. ' : '... ') + m.san
          return (
            <button
              className="example"
              key={id}
              onClick={() => jump(g.id, m.ply - 1, move + ' · ' + m.severity + ' · ' + m.kind)}
            >
              <span>
                {g.date} · {g.white} vs {g.black} · {g.result} · You played {g.color}
              </span>
              <b>
                {move} · {m.severity} (−{m.loss.toFixed(1)} pp) · {m.kind} <ArrowUpRight />
              </b>
              <span>
                {[g.opening, m.phase, m.ending, m.state, 'Best ' + m.best].filter(Boolean).join(' · ')}
              </span>
              <span>
                Before {seconds(m.start)} · Spent {seconds(m.spent)} · Left {seconds(m.left)}
              </span>
            </button>
          )
        })}
      {ids.length > count && <button onClick={() => more(count + 40)}>More positions</button>}
    </dialog>
  )
}

export function Report({ jump }: { jump: Jump }) {
  const [filter, change] = useState(defaults)
  const [data, set] = useState<Results>()
  const [error, warn] = useState('')
  const [busy, loading] = useState(true)
  const [category, choose] = useState('')
  const [selected, open] = useState<Finding>()
  const [limit, more] = useState(30)
  useEffect(() => {
    const abort = new AbortController()
    loading(true)
    warn('')
    choose('')
    more(30)
    async function refresh() {
      try {
        const response = await fetch('/api/report', {
          method: 'POST',
          signal: abort.signal,
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(filter),
        })
        if (!response.ok) throw Error(await response.text())
        const value = await response.json()
        if (!abort.signal.aborted) set(value)
      } catch (e) {
        if (!abort.signal.aborted) warn(e instanceof Error ? e.message : String(e))
      } finally {
        if (!abort.signal.aborted) loading(false)
      }
    }
    if (filter.from && filter.to && filter.from > filter.to) {
      warn('Choose an end date on or after the start date.')
      loading(false)
    } else void refresh()
    return () => abort.abort()
  }, [filter])
  const rows = data?.groups.filter((g) => !category || g.category === category) ?? []
  return (
    <main className="report">
      <div className="report-head">
        <h1>Weakness report</h1>
        {data && !busy && !error && (
          <span>
            {data.games.length} analysed games · {data.total} errors by you · {data.opponents} by
            opponents
          </span>
        )}
      </div>
      <div className="filters">
        {(['from', 'to'] as const).map((key) => (
          <label key={key}>
            {key === 'from' ? 'From' : 'To'}
            <input
              type="date"
              value={filter[key]}
              onChange={(e) => change({ ...filter, [key]: e.target.value })}
            />
          </label>
        ))}
        <label>
          Time control
          <select
            aria-label="Time control"
            value={filter.control}
            onChange={(e) => change({ ...filter, control: e.target.value })}
          >
            <option value="">All controls</option>
            {data?.controls.filter(Boolean).map((c) => (
              <option value={c} key={c}>
                {c.replace(
                  /^(\d+)(?:\+(\d+))?$/,
                  (_, base, inc) =>
                    (base % 60 === 0 ? base / 60 + ' min' : base + ' sec') +
                    (inc ? ' + ' + inc + ' sec' : ''),
                )}
              </option>
            ))}
          </select>
        </label>
        <label>
          Your color
          <select
            aria-label="Your color"
            value={filter.color}
            onChange={(e) => change({ ...filter, color: e.target.value })}
          >
            <option value="">Both sides</option>
            <option value="white">White</option>
            <option value="black">Black</option>
          </select>
        </label>
        <button onClick={() => change({ ...defaults })}>Reset</button>
      </div>
      {busy ? (
        <p role="status">Reading analysed games and checking engine lines…</p>
      ) : error ? (
        <div role="alert">
          {error}
          <button onClick={() => change({ ...filter })}>Retry</button>
        </div>
      ) : (
        data &&
        (data.games.length === 0 ? (
          <p>
            {Object.values(filter).some(Boolean)
              ? 'No games match these filters. Reset to see the whole sample.'
              : 'No analysed games matched your usernames. Configure your account, import games and run postmortem analyse.'}
          </p>
        ) : (
          <>
            <section className="leads">
              <h2>{data.top.length ? 'Where errors cost you most' : 'No established weaknesses yet'}</h2>
              {data.top.map((index, i) => (
                <button key={index} onClick={() => open(data.groups[index])}>
                  <strong>0{i + 1}</strong>
                  <span>{data.groups[index].sentence}</span>
                  <ArrowUpRight />
                </button>
              ))}
              <p>
                Highlights require {data.minimum} relevant games, errors in at least {data.hits}, and a
                higher error rate than your opponents in those games.
              </p>
            </section>
            <div className="report-head">
              <h2>Patterns by loss</h2>
              <select
                aria-label="Pattern category"
                value={category}
                onChange={(e) => choose(e.target.value)}
              >
                <option value="">All categories</option>
                {[...new Set(data.groups.map((g) => g.category))].map((c) => (
                  <option key={c}>{c}</option>
                ))}
              </select>
            </div>
            <p>
              Bars show total winning chances lost in percentage points. A move can appear in several
              rows. Select a row for its positions.
            </p>
            {data.winning > 0 && (
              <p>
                You won {data.winning - data.notWon} of {data.winning} completed games where you had at
                least a 70% chance to win on your turn.
              </p>
            )}
            <div className="patterns">
              <div className="pattern labels">
                <span>Pattern</span>
                <span>Loss (pp)</span>
                <span>Games</span>
                <span>Errors</span>
                <span>You / game</span>
                <span>Opp. / game</span>
                <span>Loss trend</span>
              </div>
              {rows.map((g) => (
                <button key={g.category + g.name} className="pattern" onClick={() => open(g)}>
                  <span>
                    <small>
                      {g.category}
                      {!g.strong ? ' · Tentative' : ''}
                    </small>
                    <b>{g.name}</b>
                  </span>
                  <span className="bar">
                    {g.loss.toFixed(1)}
                    <i style={{ width: (100 * g.loss) / (rows[0].loss || 1) + '%' }} />
                  </span>
                  <span data-name="Games">{g.games}</span>
                  <span data-name="Errors">{g.mine.length}</span>
                  <span data-name="You / game">{g.rate.toFixed(2)}</span>
                  <span data-name="Opp. / game">{g.comparison.toFixed(2)}</span>
                  <span data-name="Trend">{g.trend}</span>
                </button>
              ))}
              {!rows.length && <p>No confirmed errors in this sample.</p>}
            </div>
            <p>
              Trend compares average loss per game in the earlier and later halves of at least{' '}
              {data.minimum} dated games. A lower loss means improvement. Rates use the same games for
              both players, including games without errors. Players may have different numbers of moves
              in each situation.
            </p>
            <h2 className="sample">Games in this sample</h2>
            {data.games
              .slice()
              .reverse()
              .slice(0, limit)
              .map((g) => (
                <button key={g.id} className="sample-game" onClick={() => jump(g.id, 0, '')}>
                  <span>{g.date}</span>
                  <b>
                    {g.white} vs {g.black}
                  </b>
                  <span>
                    {g.control} · {g.color} · {g.result}
                  </span>
                  <span>{g.errors} errors</span>
                  <ArrowUpRight />
                </button>
              ))}
            {limit < data.games.length && (
              <button onClick={() => more(limit + 30)}>Show more games</button>
            )}
            {selected && (
              <Positions
                group={selected}
                data={data}
                close={() => open(undefined)}
                jump={(...args) => {
                  open(undefined)
                  jump(...args)
                }}
              />
            )}
          </>
        ))
      )}
    </main>
  )
}
