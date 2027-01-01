import { useState, useEffect, useCallback, useRef } from 'react'
import { createRoot } from 'react-dom/client'
import {
  Archive,
  ArrowUpDown,
  ChevronLeft,
  ChevronRight,
  ChevronsLeft,
  ChevronsRight,
  FolderOpen,
  Pause,
  Play,
  X,
  Upload,
  ChessKnight,
  Clock3,
} from 'lucide-react'
import { fen, opposite, type Color } from 'chessops'
import { Evaluation } from './Evaluation'
import { decode, end, tryMove, type Step, type Source, type Summary } from './replay'
import { Board } from './Board'
import { Score } from './Score'
import './style.css'
import { Report } from './Report'
import { Training } from './Training'

async function request<T>(path: string, body?: string): Promise<T> {
  const res = await fetch('/api/' + path, body === undefined ? {} : { method: 'POST', body })
  if (!res.ok) throw Error(await res.text())
  return res.json()
}

function clock(seconds?: number) {
  if (seconds === undefined) return '—'
  const t = Math.floor(seconds)
  return (
    (t >= 3600 ? Math.floor(t / 3600) + ':' : '') +
    String(Math.floor(t / 60) % 60).padStart(2, '0') +
    ':' +
    String(t % 60).padStart(2, '0')
  )
}

function App() {
  const [game, setGame] = useState(() => decode())
  const [page, setPage] = useState<'train' | 'report' | 'board'>('board')
  const [visitedReport, visitReport] = useState(false)
  const [origin, setOrigin] = useState<{ step: Step; title: string }>()
  const { root, headers, source } = game
  const [step, setStep] = useState(root)
  const [side, orient] = useState<Color>('white')
  const [playing, play] = useState(false)
  const [working, setWorking] = useState(false)
  const [arrows, setArrows] = useState(true)
  async function evaluate() {
    play(false)
    setWorking(true)
    warn('')
    try {
      step.live = await request<NonNullable<Step['live']>>('evaluate', fen.makeFen(step.pos.toSetup()))
    } catch (e) {
      warn(e instanceof Error ? e.message : String(e))
    } finally {
      setWorking(false)
    }
  }
  const [speed, tempo] = useState(1000)
  const [archive, setArchive] = useState<Summary[]>([])
  const [files, setFiles] = useState<Source[]>([])
  const [panel, show] = useState<'' | 'Archive' | 'Open PGN' | 'PGN games'>('')
  const [limit, more] = useState(100)
  const [query, search] = useState('')
  const [text, paste] = useState('')
  const [busy, loading] = useState(true)
  const [error, warn] = useState('')
  const [drag, hover] = useState(false)
  const modal = useRef<HTMLDialogElement>(null)
  const go = useCallback((s: Step) => {
    play(false)
    setStep(s)
  }, [])
  function open(which: typeof panel) {
    search('')
    warn('')
    show(which)
    play(false)
  }
  function load(src: Source, ply = 0, title = '') {
    const next = decode(src)
    let position = next.root
    for (let i = 0; i < ply; i++) {
      position = position.next[0]
      if (!position) throw Error('This position is no longer available. Refresh the report.')
    }
    setOrigin(title ? { step: position, title } : undefined)
    setPage('board')
    window.scrollTo(0, 0)
    setGame(next)
    go(position)
    orient(src.color ?? 'white')
    open('')
  }
  async function run(task: () => Promise<void>) {
    loading(true)
    warn('')
    play(false)
    try {
      await task()
    } catch (e) {
      warn(e instanceof Error ? e.message : String(e))
    } finally {
      loading(false)
    }
  }
  async function library(auto = false) {
    const games = await request<Summary[]>('games')
    setArchive(games)
    if (auto && games.length) load(await request<Source>('games/' + games[0].id))
  }
  function read(input: string | File) {
    void run(async () => {
      const raw = typeof input === 'string' ? input : await input.text()
      const { games, skipped } = await request<{ games: Source[]; skipped: number }>('replay', raw)
      setFiles(games)
      if (games.length > 1) open('PGN games')
      else load(games[0])
      paste('')
      if (skipped) warn('Skipped ' + skipped + ' invalid or nonstandard game(s).')
    })
  }
  useEffect(() => {
    void run(() => library(true))
  }, [])
  useEffect(() => {
    if (panel) modal.current?.showModal()
    else modal.current?.close()
  }, [panel])
  useEffect(() => {
    if (!playing) return
    if (!step.next.length) {
      play(false)
      return
    }
    const timer = setTimeout(() => setStep(step.next[0]), speed)
    return () => clearTimeout(timer)
  }, [playing, speed, step])
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (page !== 'board') return
      if (
        document.querySelector('dialog[open]') ||
        e.altKey ||
        e.ctrlKey ||
        e.metaKey ||
        e.target instanceof HTMLSelectElement
      )
        return
      const dest = (
        { ArrowLeft: step.parent, ArrowRight: step.next[0], Home: root, End: end(step) } as Record<
          string,
          Step | undefined
        >
      )[e.key]
      if (dest) {
        e.preventDefault()
        go(dest)
      }
    }
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [root, step, go, page])
  function player(color: Color) {
    const key = color === 'white' ? 'White' : 'Black'
    const rating = headers.get(key + 'Elo')
    const name = headers.get(key)
    return (
      <div className="player">
        <i className={color} aria-label={key} />
        <strong>{name && name !== '?' ? name : key}</strong>
        {rating && rating !== '?' && <span>{rating}</span>}
        <time className={step.pos.turn === color ? 'turn' : ''}>
          <Clock3 size={15} />
          {clock(step.clocks[color])}
        </time>
      </div>
    )
  }
  const games = panel === 'Archive' ? archive : files
  const filtered = query
    ? games.filter((g) =>
        [g.white, g.black, g.date, g.opening].join(' ').toLowerCase().includes(query.toLowerCase()),
      )
    : games
  const opening =
    source?.opening ??
    headers.get('Opening') ??
    headers.get('ECOUrl')?.split('/openings/')[1]?.replaceAll('-', ' ')
  const timeControl = headers
    .get('TimeControl')
    ?.replace(
      /^(\d+)(?:\+(\d+))?$/,
      (_, base, add) =>
        (Number(base) % 60 === 0 ? Number(base) / 60 + ' min' : base + ' sec') +
        (add ? ' + ' + add + ' sec' : ''),
    )
  const meta = [headers.get('Date'), timeControl, headers.get('Result')].filter(
    (v) => v && !v.includes('?') && v !== '*',
  )
  const message = error && (
    <div role="alert">
      {error}
      <button aria-label="Dismiss" onClick={() => warn('')}>
        <X />
      </button>
    </div>
  )
  return (
    <div
      className="app"
      onDragOver={(e) => {
        e.preventDefault()
        hover(true)
      }}
      onDragLeave={(e) => {
        if (!e.relatedTarget) hover(false)
      }}
      onDrop={(e) => {
        e.preventDefault()
        hover(false)
        if (!busy && e.dataTransfer.files[0]) read(e.dataTransfer.files[0])
      }}
    >
      <header>
        <div className="brand">
          <ChessKnight size={29} strokeWidth={1.8} />
          Postmortem
        </div>
        <button
          disabled={busy}
          onClick={() => {
            play(false)
            visitReport(true)
            setPage(page === 'report' ? 'board' : 'report')
            window.scrollTo(0, 0)
          }}
        >
          {page === 'report' ? 'Board' : 'Report'}
        </button>
        <button
          disabled={busy}
          onClick={() => {
            play(false)
            setPage(page === 'train' ? 'board' : 'train')
            window.scrollTo(0, 0)
          }}
        >
          {page === 'train' ? 'Board' : 'Train'}
        </button>
        <button
          disabled={busy}
          onClick={() => {
            open('Archive')
            void run(() => library())
          }}
        >
          <Archive />
          Archive
        </button>
        <button className="primary" disabled={busy} onClick={() => open('Open PGN')}>
          <FolderOpen />
          Open PGN
        </button>
      </header>
      {!panel && message}
      {busy && <div role="status">Loading games…</div>}
      {visitedReport && (
        <div hidden={page !== 'report'}>
          <Report
            jump={(id, ply, title) =>
              void run(async () => load(await request<Source>('games/' + id), ply, title))
            }
          />
        </div>
      )}
      {page === 'train' && (
        <Training
          jump={(id, ply, played) =>
            void run(async () => load(await request<Source>('games/' + id), ply - 1, played))
          }
        />
      )}
      {page === 'board' && (
        <main>
          <section>
            {player(opposite(side))}
            <Board
              step={step}
              side={side}
              onMove={(uci) => go(tryMove(step, uci))}
              arrow={arrows ? (step.live?.score ?? step.point?.score)?.pv[0] : undefined}
            />
            {player(side)}
          </section>
          <aside className={source?.analysis ? 'analysed' : ''}>
            <div className="info">
              <small>
                {origin?.step === step ? 'Before ' + origin.title : source ? 'Game replay' : 'Free play'}
              </small>
              <h1>
                {opening ||
                  (source
                    ? headers.get('Event')?.replace(/^\?$/, '') || 'Standard chess'
                    : 'Explore a position')}
              </h1>
              {source ? (
                <div className="meta">{meta.join('  ·  ')}</div>
              ) : (
                <p>Open a PGN, drop it here or play a move on the board.</p>
              )}
              {files.length > 1 && (
                <button className="link" onClick={() => open('PGN games')}>
                  Browse {files.length} PGN games
                </button>
              )}
            </div>
            <Evaluation
              analysis={source?.analysis}
              step={step}
              root={root}
              go={go}
              working={working}
              evaluate={evaluate}
              arrows={arrows}
              toggle={() => setArrows(!arrows)}
            />
            <div className="tools">
              <strong>Moves</strong>
              <button title="Flip board" aria-label="Flip board" onClick={() => orient(opposite(side))}>
                <ArrowUpDown /> Flip
              </button>
              <select
                aria-label="Autoplay speed"
                value={speed}
                onChange={(e) => tempo(Number(e.target.value))}
              >
                {[2000, 1000, 500, 250].map((ms) => (
                  <option key={ms} value={ms}>
                    {1000 / ms}×
                  </option>
                ))}
              </select>
            </div>
            <Score root={root} current={step} go={go} />
            <nav aria-label="Replay controls">
              <button
                aria-label="First position"
                title="Home"
                disabled={!step.parent}
                onClick={() => go(root)}
              >
                <ChevronsLeft />
              </button>
              <button
                aria-label="Previous move"
                title="Previous move (←)"
                disabled={!step.parent}
                onClick={() => go(step.parent!)}
              >
                <ChevronLeft />
              </button>
              <button
                className="primary"
                aria-label={playing ? 'Pause' : 'Play'}
                disabled={!step.next.length}
                onClick={() => play(!playing)}
              >
                {playing ? <Pause /> : <Play fill="currentColor" />}
              </button>
              <button
                aria-label="Next move"
                title="Next move (→)"
                disabled={!step.next.length}
                onClick={() => go(step.next[0])}
              >
                <ChevronRight />
              </button>
              <button
                aria-label="Last position"
                title="End"
                disabled={!step.next.length}
                onClick={() => go(end(step))}
              >
                <ChevronsRight />
              </button>
            </nav>
          </aside>
        </main>
      )}
      <dialog ref={modal} onCancel={() => open('')}>
        <div className="tools">
          <h2>{panel}</h2>
          <button aria-label="Close" onClick={() => open('')}>
            <X />
          </button>
        </div>
        {panel && message}
        {panel === 'Open PGN' ? (
          <>
            <label className="drop">
              <Upload />
              Choose or drop a PGN file
              <input
                type="file"
                accept=".pgn,text/plain"
                disabled={busy}
                onChange={(e) => {
                  if (e.target.files?.[0]) read(e.target.files[0])
                  e.target.value = ''
                }}
              />
            </label>
            <textarea
              aria-label="Paste PGN"
              placeholder="Paste PGN here"
              value={text}
              onChange={(e) => paste(e.target.value)}
            />
            <p>Temporary replay. Your archive stays unchanged.</p>
            <button className="primary" disabled={!text.trim() || busy} onClick={() => read(text)}>
              Open replay
            </button>
          </>
        ) : (
          <>
            <input
              type="search"
              aria-label="Search games"
              placeholder="Player, date or opening"
              value={query}
              onChange={(e) => search(e.target.value)}
            />
            <p>
              {busy
                ? 'Loading…'
                : games.length
                  ? filtered.length.toLocaleString() + ' games'
                  : 'No archived games. Run postmortem import or open a PGN.'}
            </p>
            <div className="games" key={query}>
              {filtered.slice(0, limit).map((g, i) => (
                <button
                  key={g.id ?? i}
                  disabled={busy}
                  onClick={() =>
                    void run(async () =>
                      load(g.id ? await request<Source>('games/' + g.id) : (g as Source)),
                    )
                  }
                >
                  <b>
                    {g.white || 'White'} vs {g.black || 'Black'}
                  </b>
                  <span>
                    {g.date} · {g.result}
                    {g.analysed ? ' · Analysed' : ''}
                  </span>
                </button>
              ))}
              {filtered.length > limit && <button onClick={() => more(limit + 100)}>Show more</button>}
            </div>
          </>
        )}
      </dialog>
      {drag && <div className="drag">Drop PGN to replay</div>}
    </div>
  )
}
createRoot(document.getElementById('root')!).render(<App />)
