// Decorations kept line by line. ProseMirror's own set, holding thousands of
// lines, takes time with the square of their number; this one is linear.

import { DecorationSet } from "../../vendor/prosemirror.js";

export class LineDecorations {
  // starts: where each paragraph begins. outer: its node decorations, sorted.
  // inner: for each paragraph, a set in its own positions, or undefined.
  constructor(starts, inner, outer = []) {
    this.starts = starts;
    this.inner = inner;
    this.outer = outer;
  }

  // What ProseMirror asks of a source of decorations.
  locals() {
    return this.outer;
  }

  localsInner() {
    return this.outer;
  }

  forChild(offset) {
    let low = 0, high = this.starts.length;
    while (low < high) {
      const mid = (low + high) >> 1;
      if (this.starts[mid] < offset) low = mid + 1;
      else high = mid;
    }
    return (this.starts[low] === offset && this.inner[low]) || DecorationSet.empty;
  }

  eq(other) {
    return this === other;
  }

  forEachSet(f) {
    for (const set of this.inner) if (set) f(set);
  }

  // Lets it be shown together with other decorations.
  get members() {
    return [this];
  }
}

// Where every paragraph of a document begins.
export function startsOf(doc) {
  const starts = [];
  doc.forEach((_, pos) => starts.push(pos));
  return starts;
}
