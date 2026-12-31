import type { Analysis, EngineLine, Step } from './replay'

function label(line: EngineLine) {
  if (line.mate === 0) return line.white === 100 ? '1–0' : '0–1'
  if (line.mate !== null) return (line.white === 100 ? '+' : '−') + 'M' + Math.abs(line.mate)
  return (line.cp! > 0 ? '+' : '') + (line.cp! / 100).toFixed(2)
}

type Props = {
  analysis?: Analysis
  root: Step
  step: Step
  go: (s: Step) => void
  evaluate: () => void
  working: boolean
  arrows: boolean
  toggle: () => void
}

function Graph({
  analysis,
  root,
  step,
  go,
}: Required<Pick<Props, 'analysis' | 'root' | 'step' | 'go'>>) {
  const points = analysis.points
  const moves: Step[] = []
  let cursor = root
  for (const point of points) {
    if (!cursor || cursor.point !== point) return null
    moves.push(cursor)
    cursor = cursor.next[0]
  }
  if (points.length < 2) return null
  const x = (i: number) => (i * 320) / (points.length - 1)
  const y = (i: number) => 57 - points[i].score.white * 0.52
  const path = points.map((_, i) => x(i) + ',' + y(i)).join(' ')
  const current = moves.indexOf(step)
  return (
    <button
      className="graph"
      aria-label="Evaluation by move. Click a position or use the replay arrow keys."
      onClick={(e) => {
        const box = e.currentTarget.getBoundingClientRect()
        const index =
          e.detail === 0
            ? Math.max(0, current + 1)
            : Math.round(((e.clientX - box.left) * (points.length - 1)) / box.width)
        go(moves[Math.min(points.length - 1, Math.max(index, 0))])
      }}
    >
      <svg viewBox="0 0 320 62" preserveAspectRatio="none" aria-hidden>
        <polygon points={'0,62 ' + path + ' 320,62'} fill="#fffefa" />
        <line x1="0" x2="320" y1="31" y2="31" stroke="#798e84" strokeDasharray="3 3" />
        <polyline points={path} fill="none" stroke="#21483e" strokeWidth="1.6" />
        {points.map(
          (p, i) =>
            p.review && (
              <g key={i} transform={`translate(${x(i)} ${y(i)})`}>
                <title>
                  {moves[i].label} · {p.review.severity}
                </title>
                <path
                  d={
                    p.review.severity === 'Blunder'
                      ? 'M0 -5 L5 4 H-5 Z'
                      : p.review.severity === 'Mistake'
                        ? 'M0 -5 L5 0 0 5 -5 0 Z'
                        : 'M-3 -3 H3 V3 H-3 Z'
                  }
                  stroke="white"
                  fill="#963f20"
                />
              </g>
            ),
        )}
        {current >= 0 && (
          <g>
            <line x1={x(current)} x2={x(current)} y1="0" y2="62" stroke="#102f27" strokeWidth="2" />
            <circle cx={x(current)} cy={y(current)} r="4" fill="#153f34" stroke="white" />
          </g>
        )}
      </svg>
    </button>
  )
}

export function Evaluation(props: Props) {
  const { analysis, step, go, working, evaluate, arrows, toggle } = props
  const line = step.live?.score ?? step.point?.score
  const review = step.point?.review
  const best = line?.san.split(' ')[0]
  return (
    <div className="evaluation">
      {line ? (
        <>
          <div className="eval-head">
            <b title="Score from White’s perspective">{label(line)}</b>
            <span>
              {step.live?.engine ?? analysis?.engine} · White {Math.round(line.white)}%
            </span>
            {best && (
              <button
                type="button"
                title={line.san}
                aria-label="Best move arrow"
                aria-pressed={arrows}
                onClick={toggle}
              >
                ↗ {best}
              </button>
            )}
          </div>
          <div
            className="balance"
            role="meter"
            aria-label="White winning chances"
            aria-valuenow={Math.round(line.white)}
            aria-valuemin={0}
            aria-valuemax={100}
            title={'White ' + line.white.toFixed(1) + '%'}
          >
            <div style={{ width: line.white + '%' }} />
          </div>
        </>
      ) : (
        <button className="analyse" onClick={evaluate} disabled={working}>
          {working ? 'Evaluating…' : 'Evaluate position'}
        </button>
      )}
      {analysis && <Graph analysis={analysis} root={props.root} step={step} go={go} />}
      {review && (
        <div className="review">
          <b title="Winning chances lost in percentage points">
            {review.severity} · −{review.loss.toFixed(1)} pp
          </b>
          <button
            title={'Return to the position before this move. ' + review.before[0].san}
            onClick={() => go(step.parent!)}
          >
            Instead {review.before[0].san.split(' ')[0]}
          </button>
        </div>
      )}
    </div>
  )
}
