import { useLayoutEffect, useRef, type ReactNode } from 'react'
import type { Step } from './replay'

export function Score({ root, current, go }: { root: Step; current: Step; go: (s: Step) => void }) {
  const list = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const area = list.current!
    const active = area.querySelector<HTMLElement>('[aria-current]')
    if (!active) {
      area.scrollTop = 0
      return
    }
    const y = active.offsetTop
    if (y < area.scrollTop || y + active.offsetHeight > area.scrollTop + area.clientHeight)
      area.scrollTop = y - area.clientHeight / 2
  }, [current])

  function move(s: Step) {
    return (
      <button aria-current={s === current ? 'step' : undefined} onClick={() => go(s)}>
        {s.label}
        {s.point?.review && (
          <span className="mark" title={s.point.review.severity} aria-label={s.point.review.severity}>
            {{ Inaccuracy: '?!', Mistake: '?', Blunder: '??' }[s.point.review.severity]}
          </span>
        )}
      </button>
    )
  }

  function line(first: Step, branch = false): ReactNode[] {
    const rows: ReactNode[] = []
    let step: Step | undefined = first
    while (step) {
      const s: Step = step
      const parent: Step = s.parent!
      const white = parent.pos.turn === 'white'
      const alternatives = branch && s === first ? [] : parent.next.slice(1)
      const pair: Step | undefined =
        white && !s.note && !alternatives.length && s.next.length === 1 && !s.next[0].custom
          ? s.next[0]
          : undefined
      const next: Step | undefined = (pair ?? s).next[0]
      rows.push(
        <div key={rows.length}>
          {s.custom && !parent.custom && <small>Your variation</small>}
          <div className="row">
            <span>{parent.pos.fullmoves}.</span>
            {white ? move(s) : <span>…</span>}
            {white ? pair && move(pair) : move(s)}
          </div>
          {(s.note || pair?.note) && <p>{s.note || pair?.note}</p>}
          {alternatives.map((alt, i) => (
            <div className="branch" key={i}>
              {!alt.custom && <small>Variation</small>}
              {line(alt, true)}
            </div>
          ))}
        </div>,
      )
      step = next
    }
    return rows
  }

  return (
    <div className="score" ref={list}>
      {root.note && <p>{root.note}</p>}
      {root.next.length ? line(root.next[0]) : <p>Play a move on the board to start a variation.</p>}
    </div>
  )
}
