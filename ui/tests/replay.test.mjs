import { test } from 'node:test'
import assert from 'node:assert/strict'
import { decode, end, tryMove } from '../src/replay.ts'

test('review scores belong to the main line, never to a side variation', () => {
  const before = { white: 50, pv: ['e2e4'] }
  const after = { white: 33, pv: ['e7e5'] }
  const { root } = decode({
    raw: '1. f3 (1. d4) *',
    analysis: {
      points: [
        { score: { white: 55 } },
        { score: { white: 28 }, review: { before: [before], after: [after] } },
      ],
    },
  })
  assert.equal(root.point.score, before)
  assert.equal(root.next[0].point.score, after)
  assert.equal(root.next[1].point, undefined)
  assert.equal(tryMove(root, 'c2c4').point, undefined)
})

test('nested alternatives carry their own positions and clocks', () => {
  const { root } = decode({
    raw: '1. e4 {Central pawn} (1. d4 d5 (1... Nf6 {[%clk 0:01:20]})) e5 *',
    clocks: [99000, 97000],
  })
  const [e4, d4] = root.next
  assert.equal(e4.note, 'Central pawn')
  assert.deepEqual(end(root).clocks, { white: 99, black: 97 })
  assert.equal(d4.next[1].clocks.black, 80)
  assert.equal(d4.next[1].parent, d4)
  assert.equal(tryMove(root, 'e2e4'), e4)
  assert.equal(tryMove(root, 'c2c4').custom, true)
  assert.equal(end(root).label, 'e5')
  assert.throws(() => tryMove(root, 'e2e5'))
})

test('black to move from a custom position and underpromotion', () => {
  const { root } = decode({
    raw: '[SetUp "1"]\n[FEN "4k3/8/8/8/8/8/1p6/4K3 b - - 0 32"]\n\n32... b1=Q+ *',
  })
  assert.equal(root.pos.fullmoves, 32)
  assert.equal(root.pos.turn, 'black')
  assert.equal(tryMove(root, 'b2b1n').label, 'b1=N')
  assert.equal(end(root).label, 'b1=Q+')
})

test('castling works with the board king destination', () => {
  const { root } = decode({ raw: '1. e4 e5 2. Nf3 Nc6 3. Bc4 Bc5 *' })
  assert.equal(tryMove(end(root), 'e1g1').label, 'O-O')
})
