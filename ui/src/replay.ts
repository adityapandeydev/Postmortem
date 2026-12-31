import { Chess, parseUci, compat, pgn, san, type Color, type Position, type SquareName } from 'chessops'

export type Summary = {
  id?: number
  white?: string
  black?: string
  date?: string
  result?: string
  opening?: string
}
export type Source = Summary & { raw: string; clocks?: (number | null)[]; color?: Color }

export type Step = {
  parent?: Step
  next: Step[]
  pos: Position
  label: string
  note: string
  last?: SquareName[]
  clocks: Partial<Record<Color, number>>
  custom?: boolean
}

function note(comments: string[] = []) {
  return comments
    .map((c) => pgn.parseComment(c).text)
    .filter(Boolean)
    .join(' ')
}

export function decode(source?: Source) {
  const game = source && pgn.parsePgn(source.raw)[0]
  if (source && !game) throw Error('Unable to read this game.')
  const headers = game?.headers ?? new Map<string, string>()
  const pos = game ? pgn.startingPosition(headers).unwrap() : Chess.default()
  const base = headers.get('TimeControl')?.match(/^(\d+)(?:\+\d+)?$/)?.[1]
  const clocks = base && !headers.has('FEN') ? { white: Number(base), black: Number(base) } : {}
  const root: Step = { pos, label: 'Start', next: [], clocks, note: note(game?.comments) }
  const queue: [Step, pgn.Node<pgn.PgnNodeData>, number | undefined][] = game
    ? [[root, game.moves, 0]]
    : []
  while (queue.length) {
    const [parent, node, index] = queue.pop()!
    node.children.forEach((child, i) => {
      const data = child.data
      const move = san.parseSan(parent.pos, data.san)
      if (!move) throw Error('Illegal PGN move or variation at ' + data.san)
      const position = parent.pos.clone()
      position.play(move)
      const main = index !== undefined && i === 0
      const ms = main ? source?.clocks?.[index] : null
      const clock =
        ms != null
          ? ms / 1000
          : data.comments?.map((c) => pgn.parseComment(c).clock).find((c) => c !== undefined)
      const marks =
        data.nags?.map((n) => ['', '!', '?', '!!', '??', '!?', '?!'][n] ?? ' $' + n).join('') ?? ''
      const step: Step = {
        pos: position,
        parent,
        next: [],
        label: data.san + marks,
        note: note([...(data.startingComments ?? []), ...(data.comments ?? [])]),
        last: compat.chessgroundMove(move),
        clocks: { ...parent.clocks, [parent.pos.turn]: clock },
      }
      parent.next.push(step)
      queue.push([step, child, main ? index + 1 : undefined])
    })
  }
  return { root, headers, source }
}

export function end(step: Step) {
  while (step.next.length) step = step.next[0]
  return step
}

export function tryMove(step: Step, uci: string) {
  const move = parseUci(uci)
  if (!move || !step.pos.isLegal(move)) throw Error('Illegal move')
  const pos = step.pos.clone()
  const label = san.makeSanAndPlay(pos, move)
  const old = step.next.find((s) => s.label.replace(/[?!]+$/, '') === label)
  if (old) return old
  const child: Step = {
    pos,
    parent: step,
    next: [],
    label,
    note: '',
    last: compat.chessgroundMove(move),
    clocks: {},
    custom: true,
  }
  step.next.push(child)
  return child
}
