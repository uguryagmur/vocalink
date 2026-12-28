#!/usr/bin/env python3
"""Scores `eval replay` output: how often the text is what the author meant.

    python3 score.py out.txt

"Heard right" rows are those where the speech model wrote every spoken word, so
a wrong result there is the fault of the rules. Capitals and a final full stop
are not counted."""
import collections, re, sys

# What should come out, where it differs from what was said.
WANT = """
begin quote it was a nightmare end quote|“it was a nightmare”
She said, begin quote, I never want to see you again, end quote.|She said, “I never want to see you again”
open quote we are leaving at dawn close quote he whispered|“we are leaving at dawn” he whispered
start quote nobody came end quote|“nobody came”
begin quote|“
it was the worst night of my life end quote|it was the worst night of my life”
end quote|”
close quote|”
unquote|”
He called it quote a minor setback unquote and left.|He called it “a minor setback” and left
single quote home end single quote|‘home’
open parenthesis she was lying close parenthesis|(she was lying)
open bracket sic close bracket|[sic]
When the rain stopped comma we went outside period|When the rain stopped, we went outside
Where are you going question mark|Where are you going?
Get out of my house exclamation mark|Get out of my house!
Stop exclamation point|Stop!
There was only one thing left colon the letter period|There was only one thing left: the letter
He waited semicolon she did not come period|He waited; she did not come
I wanted to tell him dash but I could not period|I wanted to tell him—but I could not
a well hyphen known painter|a well-known painter
I thought you loved me dot dot dot|I thought you loved me…
I thought you loved me ellipsis|I thought you loved me…
The house was empty period new line He sat down period|The house was empty.⏎He sat down
The end of summer period new paragraph Autumn came early period|The end of summer.¶Autumn came early
new paragraph|¶
new line|⏎
scratch that|<undo>
delete that|<undo>
comma|,
period|.
full stop|.
question mark|?
tırnak aç bu bir kabustu tırnak kapat|“bu bir kabustu”
Bana tırnak aç seni bir daha görmek istemiyorum tırnak kapat dedi.|Bana “seni bir daha görmek istemiyorum” dedi
tırnak aç|“
tırnak kapat|”
Yağmur durunca virgül dışarı çıktık nokta|Yağmur durunca, dışarı çıktık
Nereye gidiyorsun soru işareti|Nereye gidiyorsun?
Evimden çık ünlem işareti|Evimden çık!
Geriye tek bir şey kalmıştı iki nokta mektup nokta|Geriye tek bir şey kalmıştı: mektup
Bekledi noktalı virgül o gelmedi nokta|Bekledi; o gelmedi
Beni sevdiğini sanmıştım üç nokta|Beni sevdiğini sanmıştım…
parantez aç yalan söylüyordu parantez kapat|(yalan söylüyordu)
Ev boştu nokta yeni satır Oturdu nokta|Ev boştu.⏎Oturdu
Yaz bitti nokta yeni paragraf Sonbahar erken geldi nokta|Yaz bitti.¶Sonbahar erken geldi
yeni paragraf|¶
yeni satır|⏎
bunu sil|<undo>
virgül|,
nokta|.
soru işareti|?
"""


def key(text):
    text = text.replace("İ", "i").lower().strip()
    return text if text == "." else re.sub(r"\.(?=[”’)]?$)", "", text)


def words(text):
    return re.sub(r"[\W_]+", "", text.replace("İ", "i").lower())


want = dict(line.split("|") for line in WANT.strip().splitlines())
total = collections.Counter()
failures = collections.Counter()
said = ""
for line in open(sys.argv[1]).read().splitlines():
    if line.startswith("## "):
        said = line[3:]
        continue
    m = re.match(r"  (\d+)x (.*?)  =>  (.*)", line)
    if not m:
        continue
    n, heard, out = int(m[1]), m[2], m[3]
    kind = "prose" if said not in want else "commands"
    right = key(out) == key(want.get(said, said))
    clear = words(heard) == words(said)
    total[kind, "all"] += n
    total[kind, "all right"] += n * right
    total[kind, "heard"] += n * clear
    total[kind, "heard right"] += n * (clear and right)
    if clear and not right:
        failures[f"{heard}  =>  {out}"] += n
for kind in ("commands", "prose"):
    print(f"{kind}: {total[kind, 'all right']}/{total[kind, 'all']} right; "
          f"heard right: {total[kind, 'heard right']}/{total[kind, 'heard']}")
for text, n in failures.most_common(15):
    print(f"  {n}x {text}")
