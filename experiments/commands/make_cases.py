#!/usr/bin/env python3
"""Writes cases_tune.tsv and cases_heldout.tsv: lang, passage with the doubtful
phrase in [brackets], and whether it was meant as a command. The held-out set was
written before any prompt was tried and was not used to choose the prompt."""
import pathlib

TUNE = """
en yes We walked home [comma] tired and cold.
en no You forgot the [comma] after her name.
en yes He never came back [period]
en no It was a difficult [period] for all of us.
en yes The lights went out [period] Nobody moved.
en no The museum covers the Roman [period].
en yes There is one rule here [colon] never lie.
en no The doctor examined his [colon].
en yes I wanted to stay [dash] but I left.
en no She added a [dash] of salt.
en yes I never meant to [ellipsis]
en no An [ellipsis] can hide a great deal.
en yes She is a self [hyphen] made woman.
en no You need a [hyphen] between those words.
en yes Then everything went quiet [full stop].
en no The train shuddered to a [full stop].
en no He gave her a [quote] from the bible.
en no Can I [quote] you on that?
en yes She whispered [quote] run [unquote] and fled.
en no The builder sent a [quote] yesterday.
en yes He turned around [new line] She was gone.
en no They launched a [new line] of shoes.
en yes and that was that [new paragraph] the next morning was grey
en no Start a [new paragraph] whenever the speaker changes.
en no Don't put a [question mark] over my loyalty.
en no We [begin quote] work after lunch.
en no At the [end quote] me if you like.
en no Please [open parenthesis] of the argument for me to see it.
en yes Bring bread [comma] milk and eggs.
en yes I love you [period]
tr yes Eve döndük [virgül] çok yorgunduk.
tr no Cümledeki [virgül] yanlış yerde.
tr yes Bir daha gelmedi [nokta]
tr no Bu konuda son [nokta] henüz konmadı.
tr no En önemli [nokta] budur.
tr yes Kapı kapandı [nokta] Kimse kımıldamadı.
tr yes Tek bir kural var [iki nokta] asla yalan söyleme.
tr no Duvarda [iki nokta] gördüm.
tr yes Seni asla unutmayacağım sanmıştım [üç nokta]
tr no Listede sadece [üç nokta] eksikti.
tr no Dergi bu ay [yeni satır] ekledi.
tr yes Sonra sustu [yeni satır] ertesi gün hava griydi
tr no Romanda her [yeni paragraf] bir sürprizdi.
tr no Haritada bir [nokta] vardı.
tr yes Ekmek aldım [virgül] süt aldım.
"""

HELDOUT = """
en yes The house stood empty [period]
en yes She opened the letter [period] It was from him.
en yes He walked into the room [period]
en yes Nobody answered the door [period]
en yes I kept the ring [period]
en yes By morning the snow had covered everything [period]
en no I grew up in the Victorian [period].
en no She was on her [period] and felt awful.
en no The trial [period] ends on Friday.
en no For a long [period] nothing happened.
en no We studied that [period] of history at school.
en no The waiting [period] was the worst part.
en yes If you go [comma] I will not follow.
en yes Outside [comma] the rain kept falling.
en yes My dearest Anna [comma]
en yes She was tall [comma] thin and quiet.
en no He circled every [comma] in red ink.
en no A misplaced [comma] changed the meaning of the will.
en no I never know where the [comma] goes.
en yes He had one wish [colon] to see the sea.
en yes The note said this [colon] do not wait for me.
en no She was treated for [colon] cancer last year.
en no The surgeon removed part of her [colon].
en yes The answer was simple [dash] she had lied.
en yes He reached for the handle [dash] and froze.
en no The hundred metre [dash] was his best event.
en no He made a [dash] for the stairs.
en no Children [dash] across the yard every morning.
en yes If only I had known [ellipsis]
en no The editor hates every [ellipsis] in my draft.
en yes a twenty [hyphen] year old scandal
en no The [hyphen] in her surname was her mother's idea.
en yes There was nothing more to say [full stop].
en no Her career came to a [full stop] that winter.
en no Put a [full stop] to this nonsense.
en no I want a [quote] for the new roof.
en no He loved to [quote] old poets at dinner.
en no That is my favourite [quote] from the film.
en no She asked them to [quote] a fair price.
en yes He called it [quote] a small mistake [unquote] and shrugged.
en yes The sign read [quote] no entry [unquote] in red.
en no They want to open a [new line] of credit.
en no The factory needs a [new line] manager.
en yes I closed the book [new line] Outside it was dark.
en yes she said nothing [new line] he waited
en yes That was the last summer [new paragraph] in September everything changed
en no Every [new paragraph] felt like climbing a hill.
en no The word processor adds a [new paragraph] on its own.
en no Her silence left a [question mark] over the whole affair.
en no He is still a [question mark] to me.
en no Children [start quote] wars over nothing, she said.
en no You should [open quote] marks only for speech.
en no We waited until the [end quote] of the auction was read.
en no It was an [exclamation mark] in an otherwise dull week.
tr yes Ev bomboştu [nokta]
tr yes Mektubu açtım [nokta] Ondan gelmişti.
tr yes Kimse kapıyı açmadı [nokta]
tr yes Yüzüğü sakladım [nokta]
tr yes Sabaha kadar kar yağdı [nokta]
tr no Gözümü bir [nokta] üzerine diktim.
tr no Onunla aynı [nokta] üzerinde anlaştık.
tr no Geldiğimiz [nokta] beni korkutuyor.
tr no Haritadaki kırmızı [nokta] bizim evdi.
tr no Her [nokta] tek tek incelendi.
tr yes Gidersen [virgül] ben gelmem.
tr yes Dışarıda [virgül] yağmur durmadan yağıyordu.
tr yes Sevgili Anneciğim [virgül]
tr no Öğretmen her [virgül] için puan kırdı.
tr no Yanlış yere konan bir [virgül] her şeyi değiştirdi.
tr yes Tek bir dileği vardı [iki nokta] denizi görmek.
tr yes Notta şöyle yazıyordu [iki nokta] beni bekleme.
tr no İki şehir arasında [iki nokta] işaretledim.
tr no Kağıda [iki nokta] koydu ve çizgiyle birleştirdi.
tr yes Keşke bilseydim [üç nokta]
tr no Toplantıda [üç nokta] öne çıktı.
tr no Raporda [üç nokta] dikkatimi çekti.
tr no Fabrika [yeni satır] kurmak için kredi aldı.
tr yes Kitabı kapattım [yeni satır] dışarısı karanlıktı
tr yes O yaz bitti [yeni paragraf] eylülde her şey değişti
tr no Yazar her [yeni paragraf] için saatlerce düşünür.
tr no Onun durumu hâlâ bir [soru işareti] benim için.
"""

here = pathlib.Path(__file__).parent
for name, cases in (("cases_tune.tsv", TUNE), ("cases_heldout.tsv", HELDOUT)):
    lines = [line.split(" ", 2) for line in cases.strip().splitlines()]
    out = []
    for lang, answer, text in lines:
        # A case scores one phrase; with two marked, each gets its own line.
        parts = text.split("[")
        for k in range(1, len(parts)):
            marked = "".join(
                ("[" if i == k else "") + (p if i == k else p.replace("]", ""))
                for i, p in enumerate(parts) if i
            )
            out.append(f"{lang}\t{parts[0]}{marked}\t{answer}\n")
    (here / name).write_text("".join(out))
    print(name, len(out))
