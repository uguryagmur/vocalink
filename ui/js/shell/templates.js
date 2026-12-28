// What a new document can start with. Words in [brackets] are to be replaced.

const p = (text, more = {}) => ({ style: "p", runs: text ? [{ text }] : [], ...more });
const styled = (style) => (text, more) => p(text, { style, ...more });
const title = styled("title"), h1 = styled("h1"), h2 = styled("h2");
const bullet = (text) => p(text, { list: { kind: "bullet", level: 0 } });
const number = (text) => p(text, { list: { kind: "number", level: 0 } });
const lines = (source) => source.split("\n").map((line) => p(line));

export const TEMPLATES = [
  { id: "letter", name: "Letter", title: "Letter", mode: "rich", blocks: [
    p("[Your name]", { align: "right" }), p("[Your address]", { align: "right" }), p(""),
    p("[Date]"), p(""), p("Dear [name],"), p("I am writing to "), p(""), p("With kind regards,"), p("[Your name]")] },
  { id: "chapter", name: "Novel chapter", title: "Chapter one", mode: "rich", blocks: [
    h1("Chapter One", { align: "center" }), p("[Where and when]", { align: "center", runs: [{ text: "[Where and when]", i: true }] }), p("")] },
  { id: "meeting", name: "Meeting notes", title: "Meeting notes", mode: "rich", blocks: [
    title("Meeting notes"), p("Date: "), p("Present: "), h2("Topics"), bullet("[First topic]"), h2("Decisions"), bullet("[What was decided]"),
    h2("To do"), bullet("[Who does what, by when]")] },
  { id: "contract", name: "Contract", title: "Agreement", mode: "rich", blocks: [
    title("Agreement"), p("This agreement is made on [date] between [first party] and [second party]."),
    h2("Terms"), number("Subject. [What is agreed]"), number("Payment. [How much, and when]"), number("Duration. [From when to when]"),
    number("Ending. [How either side may end it]"), h2("Signatures"), p("[First party] ______________________"), p("[Second party] ______________________")] },
  { id: "blog", name: "Blog post", title: "Blog post", mode: "markdown", blocks: lines("# [Title]\n\n*[One sentence that makes people read on.]*\n\n## [First part]\n\n\n## [Second part]\n\n- [A point]\n") },
];
