import { useCallback, useEffect, useMemo, useState } from 'react'
import { Chess, fen } from 'chessops'
import { Board } from './Board'
import type { Step } from './replay'
import './training.css'

type Queue = {
  total: number
  due: number
  upcoming: number | null
  puzzle: { id: number; fen: string; attempts: number } | null
}
type Result = {
  solved: boolean
  attempt: string
  best: string
  line: string
  played: string
  game: number
  ply: number
  due: number
}
async function training<T>(body: object): Promise<T> {
  const response = await fetch('/api/training', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  })
  if (!response.ok) throw Error(await response.text())
  return response.json()
}
function date(seconds: number) {
  return new Date(seconds * 1000).toLocaleString(undefined, {
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
  })
}

export function Training({ jump }: { jump: (id: number, ply: number, played: string) => void }) {
  const [queue, setQueue] = useState<Queue>()
  const [result, setResult] = useState<Result>()
  const [pending, setPending] = useState(true)
  const [error, setError] = useState('')
  const puzzle = queue?.puzzle
  const step = useMemo<Step | undefined>(
    () =>
      puzzle
        ? {
            pos: Chess.fromSetup(fen.parseFen(puzzle.fen).unwrap()).unwrap(),
            label: 'Start',
            next: [],
            note: '',
            clocks: {},
          }
        : undefined,
    [puzzle],
  )
  const next = useCallback(async () => {
    setPending(true)
    setError('')
    try {
      setQueue(await training<Queue>({ action: 'next' }))
      setResult(undefined)
      window.scrollTo(0, 0)
    } catch (e) {
      setError(String(e))
    } finally {
      setPending(false)
    }
  }, [])
  useEffect(() => {
    void next()
  }, [next])
  useEffect(() => {
    if (puzzle || !queue?.upcoming || error) return
    const delay = Math.min(86400000, Math.max(1000, queue.upcoming * 1000 - Date.now() + 500))
    const timer = setTimeout(next, delay)
    return () => clearTimeout(timer)
  }, [queue, puzzle, error, next])
  async function answer(uci: string) {
    if (!puzzle || pending || result) return
    setPending(true)
    try {
      setResult(
        await training<Result>({ action: 'answer', id: puzzle.id, attempts: puzzle.attempts, uci }),
      )
    } catch (e) {
      setError(String(e))
    } finally {
      setPending(false)
    }
  }
  if (error)
    return (
      <div className="training-state" role="alert">
        <h1>Training interrupted</h1>
        <p>{error}</p>
        <button className="primary" onClick={next} disabled={pending}>
          Reload puzzles
        </button>
      </div>
    )
  if (!queue || !step || !puzzle)
    return (
      <div className="training-state" role="status">
        <small>Training</small>
        {pending ? (
          <h1>Preparing puzzles…</h1>
        ) : (
          <>
            <h1>{queue?.total ? 'All caught up' : 'No puzzles yet'}</h1>
            <p>
              {queue?.upcoming
                ? 'Next review · ' + date(queue.upcoming)
                : 'Analyse games from your linked account. Training uses confirmed mistakes with a clear better move.'}
            </p>
            <button className="primary" onClick={next}>
              Check again
            </button>
          </>
        )}
      </div>
    )
  const side = step.pos.turn
  return (
    <main className="training">
      <section>
        <div className="player">
          <i className={side} />
          <strong>{side === 'white' ? 'White' : 'Black'} to move</strong>
          <span>
            {queue.due - Number(!!result)} due · {queue.total} total
          </span>
        </div>
        <Board
          key={puzzle.id}
          step={step}
          side={side}
          onMove={pending || result ? undefined : answer}
          arrow={result?.best}
        />
      </section>
      <aside aria-live="polite">
        <small>{puzzle.attempts ? 'Review' : 'New puzzle'}</small>
        {result ? (
          <>
            <h1>{result.solved ? 'Correct' : 'Missed this one'}</h1>
            <dl>
              <dt>Your move</dt>
              <dd>{result.attempt}</dd>
              <dt>In the game</dt>
              <dd>{result.played}</dd>
            </dl>
            <small>Best line</small>
            <div className="solution">{result.line}</div>
            <p>Next review · {date(result.due)}</p>
            <div className="training-actions">
              <button onClick={() => jump(result.game, result.ply, result.played)}>View game</button>
              <button className="primary" disabled={pending} onClick={next}>
                {queue.due > 1 ? 'Next puzzle' : 'Finish'}
              </button>
            </div>
          </>
        ) : (
          <>
            <h1>{pending ? 'Checking move…' : 'Find a better move'}</h1>
            <p>Play one move on the board. Any move close to Stockfish’s best counts.</p>
          </>
        )}
      </aside>
    </main>
  )
}
