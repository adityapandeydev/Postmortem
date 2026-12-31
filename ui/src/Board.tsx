import { useLayoutEffect, useRef, useState } from 'react'
import { Chessground } from '@lichess-org/chessground'
import { compat, fen, parseSquare, type Color } from 'chessops'
import { tryMove, type Step } from './replay'
import '@lichess-org/chessground/assets/chessground.base.css'
import '@lichess-org/chessground/assets/chessground.cburnett.css'

export function Board({ step, side, go }: { step: Step; side: Color; go: (s: Step) => void }) {
  const host = useRef<HTMLDivElement>(null)
  const api = useRef<ReturnType<typeof Chessground> | null>(null)
  const [promotion, promote] = useState('')
  useLayoutEffect(() => {
    api.current = Chessground(host.current!, {
      premovable: { enabled: false },
      drawable: { enabled: false },
      animation: { enabled: !matchMedia('(prefers-reduced-motion: reduce)').matches, duration: 165 },
    })
    return () => api.current?.destroy()
  }, [])
  useLayoutEffect(() => {
    const p = step.pos
    api.current!.set({
      fen: fen.makeFen(p.toSetup()),
      orientation: side,
      turnColor: p.turn,
      check: p.isCheck(),
      lastMove: step.last,
      selected: undefined,
      movable: {
        free: false,
        color: p.turn,
        dests: compat.chessgroundDests(p),
        rookCastle: false,
        events: {
          after(from, to) {
            if (p.board.get(parseSquare(from)!)?.role === 'pawn' && /[18]$/.test(to)) promote(from + to)
            else go(tryMove(step, from + to))
          },
        },
      },
    })
  }, [step, side, go, promotion])
  return (
    <div className="board" aria-label="Chessboard">
      <div ref={host} className="cg-wrap" />
      {promotion && (
        <dialog
          ref={(d) => {
            if (d && !d.open) d.showModal()
          }}
          onCancel={() => promote('')}
        >
          <h2>Promote pawn</h2>
          {['Queen', 'Rook', 'Bishop', 'Knight'].map((name, i) => (
            <button
              key={name}
              onClick={() => {
                go(tryMove(step, promotion + 'qrbn'[i]))
                promote('')
              }}
            >
              {name}
            </button>
          ))}
        </dialog>
      )}
    </div>
  )
}
