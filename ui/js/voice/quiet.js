// Where speech without a pause is best cut: at its quietest moment, so that no
// word is cut in two.

// `loud`: the loudness of pieces of equal length. The middle of the quietest
// stretch of 2 × `radius` + 1 pieces that begins and ends within [from, to).
export function quietest(loud, from, to, radius) {
  let best = to, least = Infinity;
  for (let i = from + radius; i < to - radius; i++) {
    let sum = 0;
    for (let j = i - radius; j <= i + radius; j++) sum += loud[j];
    if (sum < least) [least, best] = [sum, i];
  }
  return best;
}
