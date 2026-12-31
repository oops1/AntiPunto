//! Буфер текущего набора и решения модели.

use crate::keymap::{KEYMAP, OTHER, PAD, SPACE};
use crate::lists::{Lists, norm};
use crate::ov::{Model, W};

const MAX_LEN: usize = 256;
/// Позже можно перевернуть слово, если на своей границе было выше.
const RETRO_MIN: f32 = 0.3;
/// Короткие слова решаются только по контексту.
const SHORT: usize = 2;

/// Настоящие короткие слова: такие не переворачиваем.
const SHORT_EN: &[&str] = &[
    "a", "i", "am", "an", "as", "at", "be", "by", "do", "go", "he", "hi", "if", "in", "is", "it", "me", "my", "no",
    "of", "oh", "ok", "on", "or", "so", "to", "up", "us", "we", "vs", "tv", "pc", "id", "ui", "os", "js", "db",
];
const SHORT_RU: &[&str] = &[
    "а", "б", "в", "ж", "и", "к", "о", "с", "у", "я", "ад", "ай", "ах", "бы", "во", "вы", "да", "до", "ее", "её", "ей",
    "же", "за", "из", "им", "их", "ко", "ли", "мы", "на", "не", "ни", "но", "ну", "об", "ой", "он", "от", "ох", "по",
    "со", "то", "ты", "уж", "эх", "юг", "яд",
];

fn real_short_word(word: &[Ch]) -> bool {
    let w: String = word.iter().map(Ch::render).filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect();
    let lay = word.iter().find(|c| !KEYMAP.neutral(c.tok)).map_or(0, |c| c.lay);
    let list = if lay == crate::keymap::RU { SHORT_RU } else { SHORT_EN };
    list.contains(&w.as_str())
}

/// Слово окна с буквами — для правила одной буквы.
#[derive(Clone, Copy)]
struct Word {
    a: usize,
    b: usize,
    /// Раскладка на экране.
    lay: u8,
    /// Раскладка при наборе.
    typed: u8,
    /// Нужная раскладка, если слово просится перевернуть.
    want: Option<u8>,
    /// Одна буква: сама по себе не переворачивается.
    single: bool,
}

/// Одна буква («d», «с») меняет раскладку только вместе с соседним словом.
/// Соседи считаются по словам с буквами: число или тире между ними не мешают.
fn with_neighbours(words: &[Word]) -> Vec<(usize, usize, u8)> {
    let n = words.len();
    // слева слово, набранное в нужной букве раскладке: раскладку сменили нарочно
    let chosen = |i: usize| {
        i > 0 && {
            let l = &words[i - 1];
            l.want.is_none() && l.lay == l.typed && Some(l.lay) == words[i].want
        }
    };
    // буквы подряд после такой («точки x y z»): друг другу не опора
    let mut run = vec![false; n];
    for i in 0..n {
        let w = &words[i];
        let after = i > 0 && {
            let l = &words[i - 1];
            // оставленная буква в той же раскладке — тоже часть перечня
            let kept = l.single && l.want.is_none() && l.lay == l.typed && l.typed == w.typed;
            kept || (run[i - 1] && l.want == w.want)
        };
        run[i] = w.single && w.want.is_some() && (chosen(i) || after);
    }
    let mut flip: Vec<bool> = words.iter().map(|w| w.want.is_some() && !w.single).collect();
    loop {
        let mut changed = false;
        for i in 0..n {
            let w = &words[i];
            if flip[i] || !w.single || w.want.is_none() || chosen(i) {
                continue;
            }
            // сосед переворачивается туда же, либо это такая же буква
            let with = |j: usize| {
                let o = &words[j];
                let ok = if o.single { !run[i] && (flip[j] || !run[j]) } else { flip[j] };
                o.want == w.want && ok
            };
            // слово справа перевёрнуто раньше: буква набрана до него
            let turned = |j: usize| {
                let o = &words[j];
                o.want.is_none() && o.lay != o.typed && Some(o.lay) == w.want
            };
            if (i > 0 && with(i - 1)) || (i + 1 < n && (with(i + 1) || turned(i + 1))) {
                flip[i] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    words.iter().zip(flip).filter(|(_, f)| *f).filter_map(|(w, _)| w.want.map(|want| (w.a, w.b, want))).collect()
}

/// Слово для орфографии: (кавычки слева, знаки справа, русское ли).
pub fn spell_core(text: &[char]) -> Option<(usize, usize, bool)> {
    spell_core_from(text, 3)
}

/// То же с нижней границей длины: слова из двух букв проверяет только языковая модель по контексту.
pub fn spell_core_from(text: &[char], min_len: usize) -> Option<(usize, usize, bool)> {
    let lead = text.iter().take_while(|c| "(\"«'".contains(**c)).count();
    let trail = text.iter().rev().take_while(|c| ".,!?;:)\"»'".contains(**c)).count();
    if lead + trail >= text.len() {
        return None;
    }
    let core = &text[lead..text.len() - trail];
    let ru = core.iter().all(|&c| ('а'..='я').contains(&c) || c == 'ё');
    let en = core.iter().all(|c| c.is_ascii_lowercase());
    ((min_len..=20).contains(&core.len()) && (ru || en)).then_some((lead, trail, ru))
}

#[derive(Clone, Copy)]
pub struct Ch {
    pub tok: u8,
    /// Раскладка на экране (после правок).
    pub lay: u8,
    /// Раскладка в момент нажатия: её видит модель.
    pub typed: u8,
    /// Символ для OTHER (цифровой блок).
    pub raw: char,
}

impl Ch {
    pub fn new(tok: u8, lay: u8, raw: char) -> Ch {
        Ch { tok, lay, typed: lay, raw }
    }

    pub fn render(&self) -> char {
        if self.tok == OTHER { self.raw } else { KEYMAP.char_of(self.tok, self.lay) }
    }
}

/// Что поменять: слово и нужная раскладка; буфер ещё не тронут.
#[derive(Clone)]
pub struct Plan {
    flips: Vec<(usize, usize, u8)>,
    first: usize,
    end: usize,
}

/// Правка экрана: стереть erase символов, напечатать text.
pub struct Fix {
    pub erase: usize,
    pub text: String,
    pub old: String,
    pub new_lay: u8,
    pub last_flipped: bool,
}

/// Слово по началу: вероятность на своей границе и была ли правка.
#[derive(Clone)]
struct Seen {
    start: usize,
    first_p: f32,
    done: bool,
}

/// Последние русские слова набора: окно для расстановки пробелов.
pub struct Tail {
    /// Начало первого слова и конец последнего.
    pub a: usize,
    pub b: usize,
    pub words: Vec<String>,
    pub left: String,
    pub right: String,
}

#[derive(Default, Clone)]
pub struct Buffer {
    pub chars: Vec<Ch>,
    seen: Vec<Seen>,
}

impl Buffer {
    pub fn clear(&mut self) {
        self.chars.clear();
        self.seen.clear();
    }

    pub fn push(&mut self, ch: Ch) {
        if self.chars.len() >= MAX_LEN {
            let cut = MAX_LEN / 2;
            self.chars.drain(..cut);
            self.seen.retain_mut(|w| {
                w.start = w.start.wrapping_sub(cut);
                w.start < MAX_LEN
            });
        }
        self.chars.push(ch);
    }

    pub fn pop(&mut self) {
        self.chars.pop();
        let n = self.chars.len();
        // слово стёрто или правится: прежняя оценка недействительна
        let chars = &self.chars;
        self.seen.retain(|w| w.start < n && chars[w.start..].iter().any(|c| c.tok == SPACE));
    }

    pub fn has_word(&self) -> bool {
        self.chars.last().is_some_and(|c| c.tok != SPACE)
    }

    /// Только что закончено слово: последний пробел после буквы.
    pub fn word_just_ended(&self) -> bool {
        let n = self.chars.len();
        n >= 2 && self.chars[n - 1].tok == SPACE && self.chars[n - 2].tok != SPACE
    }

    fn spans(&self, end: usize) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut s = None;
        for (i, c) in self.chars.iter().enumerate().take(end) {
            match (c.tok == SPACE, s) {
                (false, None) => s = Some(i),
                (true, Some(a)) => {
                    out.push((a, i));
                    s = None;
                }
                _ => {}
            }
        }
        if let Some(a) = s {
            out.push((a, end));
        }
        out
    }

    fn window_start(&self, end: usize) -> usize {
        let lo = end.saturating_sub(W);
        let mut s = lo;
        while s > 0 && s < end && self.chars[s - 1].tok != SPACE {
            s += 1;
        }
        while s < end && self.chars[s].tok == SPACE {
            s += 1;
        }
        if s < end {
            return s;
        }
        s = end;
        while s > lo && self.chars[s - 1].tok != SPACE {
            s -= 1;
        }
        s
    }

    /// Вероятности по окну [s, end) исходного набора.
    fn run(&self, model: &mut Model, s: usize, end: usize) -> Result<[f32; W], String> {
        let off = W - (end - s);
        let mut tok = [PAD as i32; W];
        let mut lay = [0i32; W];
        for (i, c) in self.chars[s..end].iter().enumerate() {
            tok[off + i] = c.tok as i32;
            lay[off + i] = c.typed as i32;
        }
        model.run(&tok, &lay)
    }

    /// Прогон модели по окну, кончающемуся последним словом.
    pub fn plan(&mut self, model: &mut Model, threshold: f32, lists: &Lists) -> Result<Option<Plan>, String> {
        let mut end = self.chars.len();
        while end > 0 && self.chars[end - 1].tok == SPACE {
            end -= 1;
        }
        if end == 0 {
            return Ok(None);
        }
        let s = self.window_start(end);
        let off = W - (end - s);
        let p = self.run(model, s, end)?;

        // слова окна, в которых есть буквы
        let mut words = Vec::new();
        for (a, b) in self.spans(end) {
            if a < s {
                continue;
            }
            let (sum, n) = (a..b)
                .filter(|&i| !KEYMAP.neutral(self.chars[i].tok))
                .fold((0f32, 0), |(acc, n), i| (acc + p[off + i - s], n + 1));
            if n == 0 {
                continue;
            }
            let pm = sum / n as f32;
            let allowed = match self.seen.iter().find(|w| w.start == a) {
                Some(w) => !w.done && (n <= SHORT || w.first_p > RETRO_MIN),
                None => {
                    self.seen.push(Seen { start: a, first_p: pm, done: false });
                    true
                }
            };
            let core = (a..b).find(|&i| !KEYMAP.neutral(self.chars[i].tok)).unwrap_or(a);
            let lay = self.chars[core].lay;
            let shown = norm(self.chars[a..b].iter().map(Ch::render));
            let other = norm(self.chars[a..b].iter().map(|c| Ch { lay: 1 - c.lay, ..*c }.render()));
            let forced = lists.force.contains(&other);
            let mut want = self.chars[core].typed ^ (pm > threshold) as u8;
            if forced {
                want = 1 - lay;
            }
            // «не трогать» сильнее всего; «всегда исправлять» сильнее словаря коротких слов
            // желанное слово уже на экране — не трогать
            let keep = lists.ignore.contains(&shown)
                || lists.force.contains(&shown)
                || (!forced && n <= SHORT && real_short_word(&self.chars[a..b]));
            let want = (allowed && !keep && want != lay).then_some(want);
            words.push(Word { a, b, lay, typed: self.chars[core].typed, want, single: n == 1 && !forced });
        }
        let flips = with_neighbours(&words);
        Ok(flips.iter().map(|f| f.0).min().map(|first| Plan { flips, first, end }))
    }

    /// Диагностика: средняя вероятность «перевернуть» по словам окна.
    pub fn probe(&self, model: &mut Model) -> Result<Vec<(String, f32)>, String> {
        let end = self.chars.len();
        let s = self.window_start(end);
        let off = W - (end - s);
        let p = self.run(model, s, end)?;
        Ok(self
            .spans(end)
            .into_iter()
            .filter(|&(a, _)| a >= s)
            .map(|(a, b)| {
                let word: String = self.chars[a..b].iter().map(Ch::render).collect();
                let v: Vec<f32> =
                    (a..b).filter(|&i| !KEYMAP.neutral(self.chars[i].tok)).map(|i| p[off + i - s]).collect();
                (word, v.iter().sum::<f32>() / v.len().max(1) as f32)
            })
            .collect())
    }

    /// Решение пользователя: слова в буфере больше не трогать.
    pub fn freeze(&mut self) {
        let end = self.chars.len();
        for (a, _) in self.spans(end) {
            match self.seen.iter_mut().find(|w| w.start == a) {
                Some(w) => w.done = true,
                None => self.seen.push(Seen { start: a, first_p: 0.0, done: true }),
            }
        }
    }

    /// Последнее законченное слово для орфографии: границы его букв, сами буквы,
    /// контекст слева и язык (true — русский). Только строчные буквы одного алфавита.
    pub fn spell_target(&self) -> Option<(usize, usize, String, String, bool)> {
        self.spell_target_from(3)
    }

    pub fn spell_target_from(&self, min_len: usize) -> Option<(usize, usize, String, String, bool)> {
        let mut end = self.chars.len();
        while end > 0 && self.chars[end - 1].tok == SPACE {
            end -= 1;
        }
        let &(a, b) = self.spans(end).last()?;
        let text: Vec<char> = self.chars[a..b].iter().map(Ch::render).collect();
        let (lead, trail, ru) = spell_core_from(&text, min_len)?;
        let core: String = text[lead..text.len() - trail].iter().collect();
        let ctx: String = self.chars[..a + lead].iter().map(Ch::render).collect();
        Some((a + lead, b - trail, core, ctx, ru))
    }

    /// До max последних русских слов через один пробел.
    /// skip — самое последнее слово лишь контекст справа.
    pub fn tail_words(&self, max: usize, skip: bool) -> Option<Tail> {
        let mut end = self.chars.len();
        while end > 0 && self.chars[end - 1].tok == SPACE {
            end -= 1;
        }
        let spans = self.spans(end);
        let n = spans.len().checked_sub(skip as usize).filter(|&n| n > 0)?;
        let word = |a: usize, b: usize| -> Option<String> {
            let ok = |c: &Ch| {
                c.lay == crate::keymap::RU && matches!(c.render().to_lowercase().next(), Some('а'..='я' | 'ё'))
            };
            (a < b && self.chars[a..b].iter().all(ok)).then(|| self.chars[a..b].iter().map(Ch::render).collect())
        };
        let (la, lb) = spans[n - 1];
        // знаки после последнего слова — уже текст справа
        let trail = self.chars[la..lb].iter().rev().take_while(|c| ".,!?;:)".contains(c.render())).count();
        let b = lb - trail;
        let mut words = vec![word(la, b)?];
        let mut a = la;
        for &(pa, pb) in spans[..n - 1].iter().rev().take(max - 1) {
            if pb + 1 != a {
                break;
            }
            let Some(w) = word(pa, pb) else { break };
            words.insert(0, w);
            a = pa;
        }
        if words.len() < 2 {
            return None;
        }
        let text = |r: std::ops::Range<usize>| self.chars[r].iter().map(Ch::render).collect::<String>();
        Some(Tail { a, b, words, left: text(0..a), right: text(b..end) })
    }

    /// Заменить символы [a, b) словом new в раскладке слова; слово больше не трогать.
    pub fn replace_word(&mut self, a: usize, b: usize, new: &str) -> bool {
        let lay = self.chars[a].lay;
        let Some(chs): Option<Vec<Ch>> =
            new.chars().map(|c| KEYMAP.token_of(c, lay).map(|t| Ch::new(t, lay, c))).collect()
        else {
            return false;
        };
        let n = chs.len();
        let delta = n as isize - (b - a) as isize;
        self.chars.splice(a..b, chs);
        for w in &mut self.seen {
            if w.start > a {
                w.start = (w.start as isize + delta) as usize;
            }
        }
        // в разбивке «в чем» слов два: не трогать оба
        let spans = self.spans(self.chars.len());
        let first = spans.iter().map(|s| s.0).filter(|&s| s <= a).max().unwrap_or(a);
        for start in spans.into_iter().map(|s| s.0).filter(|&s| s >= first && s < a + n) {
            match self.seen.iter_mut().find(|w| w.start == start) {
                Some(w) => w.done = true,
                None => self.seen.push(Seen { start, first_p: 0.0, done: true }),
            }
        }
        true
    }

    /// Pause/Break: перевернуть последнее слово, что бы ни думала модель.
    pub fn flip_last(&mut self) -> Option<Fix> {
        let mut end = self.chars.len();
        while end > 0 && self.chars[end - 1].tok == SPACE {
            end -= 1;
        }
        let (a, b) = *self.spans(end).last()?;
        let core = (a..b).find(|&i| !KEYMAP.neutral(self.chars[i].tok)).unwrap_or(a);
        let want = 1 - self.chars[core].lay;
        let fix = self.apply(Plan { flips: vec![(a, b, want)], first: a, end: b });
        self.freeze();
        Some(fix)
    }

    /// Применить план; набранное после слова идёт в новой раскладке.
    pub fn apply(&mut self, plan: Plan) -> Fix {
        let old: String = self.chars[plan.first..].iter().map(Ch::render).collect();
        let last_flipped = plan.flips.iter().any(|f| f.1 == plan.end);
        for &(a, b, want) in &plan.flips {
            for c in &mut self.chars[a..b] {
                c.lay = want;
            }
            if let Some(w) = self.seen.iter_mut().find(|w| w.start == a) {
                w.done = true;
            }
        }
        let new_lay = self.chars[..plan.end].iter().rev().find(|c| !KEYMAP.neutral(c.tok)).map_or(0, |c| c.lay);
        if last_flipped {
            for c in &mut self.chars[plan.end..] {
                c.lay = new_lay;
            }
        }
        let text: String = self.chars[plan.first..].iter().map(Ch::render).collect();
        Fix { erase: self.chars.len() - plan.first, text, old, new_lay, last_flipped }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::{EN, RU};

    fn typed(text: &str, lay: u8) -> Buffer {
        let mut b = Buffer::default();
        for c in text.chars() {
            let tok = if c == ' ' { SPACE } else { KEYMAP.token_of(c, lay).unwrap() };
            b.push(Ch::new(tok, lay, c));
        }
        b
    }

    #[test]
    fn flip_last_word() {
        let mut b = typed("ghbdtn ", EN);
        let fix = b.flip_last().unwrap();
        assert_eq!((fix.erase, fix.text.as_str(), fix.new_lay), (7, "привет ", RU));
        // повторно модель это слово не тронет
        assert!(b.seen.iter().all(|w| w.done));
    }

    #[test]
    fn flip_last_skips_trailing_spaces_and_keeps_earlier_words() {
        let mut b = typed("ok hello  ", EN);
        let fix = b.flip_last().unwrap();
        assert_eq!(fix.text, "руддщ  ");
        assert_eq!(fix.erase, 7);
    }

    #[test]
    fn tail_of_russian_words() {
        let b = typed("12 я еще им огу, принять ", RU);
        // последнее слово — контекст справа
        let t = b.tail_words(4, true).unwrap();
        assert_eq!(t.words, ["я", "еще", "им", "огу"]);
        assert_eq!((t.left.as_str(), t.right.as_str()), ("12 ", ", принять"));
        assert_eq!(b.chars[t.a..t.b].iter().map(Ch::render).collect::<String>(), "я еще им огу");
        // сразу: окно кончается последним словом
        let t = typed("я еще им огу. ", RU).tail_words(2, false).unwrap();
        assert_eq!((t.words.join(" ").as_str(), t.right.as_str()), ("им огу", "."));
        // знак внутри окна его рвёт
        assert!(b.tail_words(4, false).is_none());
        // два пробела и чужие знаки рвут окно
        assert!(typed("им  огу ", RU).tail_words(4, false).is_none());
        assert_eq!(typed("а, им огу ", RU).tail_words(4, false).unwrap().words, ["им", "огу"]);
        assert!(typed("hello ", EN).tail_words(4, false).is_none());
    }

    #[test]
    fn real_short_words() {
        assert!(real_short_word(&typed("на", RU).chars));
        assert!(real_short_word(&typed("is", EN).chars));
        assert!(!real_short_word(&typed("yf", EN).chars));
    }

    /// Слова подряд: (раскладка при наборе, на экране, нужная, одна ли буква).
    fn flipped(spec: &[(u8, u8, Option<u8>, bool)]) -> Vec<usize> {
        let words: Vec<Word> = spec
            .iter()
            .enumerate()
            .map(|(i, &(typed, lay, want, single))| Word { a: i * 10, b: i * 10 + 1, lay, typed, want, single })
            .collect();
        with_neighbours(&words).iter().map(|f| f.0 / 10).collect()
    }

    #[test]
    fn single_letter_flips_only_with_neighbour() {
        let letter = (EN, EN, Some(RU), true);
        let word = (EN, EN, Some(RU), false);
        let native = (RU, RU, None, false);
        let turned = (EN, RU, None, false);
        // «d»: буква одна — не трогать
        assert!(flipped(&[letter]).is_empty());
        // «z d rehct»: обе буквы уходят вместе со словом
        assert_eq!(flipped(&[letter, letter, word]), vec![0, 1, 2]);
        // «b z»: две буквы подряд поддерживают друг друга
        assert_eq!(flipped(&[letter, letter]), vec![0, 1]);
        // «d rehct», слово перевёрнуто раньше: буква идёт за ним
        assert_eq!(flipped(&[letter, turned]), vec![0]);
        // «курсе d»: после исправленного слова раскладка уже верная, букву набрали нарочно
        assert!(flipped(&[turned, letter]).is_empty());
        // «на диске d kt;bn»: перед буквой раскладку сменили — слово чиним, букву нет
        assert_eq!(flipped(&[native, native, letter, word]), vec![3]);
        // «отрезок b c», «точки x y z»: то же с несколькими буквами
        assert!(flipped(&[native, letter, letter]).is_empty());
        assert!(flipped(&[native, letter, letter, letter]).is_empty());
        // первую букву модель не тронула — остальные всё равно перечень
        assert!(flipped(&[native, (EN, EN, None, true), letter, letter]).is_empty());
        // «на диске d b ghjdthm»: вторая буква уходит со своим словом, первая остаётся
        assert_eq!(flipped(&[native, letter, letter, word]), vec![2, 3]);
        // между буквой и перевёрнутым словом есть другое
        assert_eq!(flipped(&[letter, (EN, EN, None, false), word]), vec![2]);
        // сосед переворачивается в другую сторону — не опора
        assert_eq!(flipped(&[(RU, RU, Some(EN), false), letter]), vec![0]);
    }

    #[test]
    fn spell_target_strips_punctuation() {
        let b = typed("я создал преокт, ", RU);
        let (a, e, word, ctx, ru) = b.spell_target().unwrap();
        assert_eq!((word.as_str(), ctx.as_str(), ru), ("преокт", "я создал ", true));
        assert_eq!((a, e), (9, 15));
    }

    #[test]
    fn spell_target_skips_capitals_and_short() {
        assert!(typed("я видел Чукалина ", RU).spell_target().is_none());
        assert!(typed("да ", RU).spell_target().is_none());
        // двухбуквенное — только по явному запросу (перепроверка с языковой моделью)
        let (_, _, word, _, ru) = typed("скажи оп ", RU).spell_target_from(2).unwrap();
        assert_eq!((word.as_str(), ru), ("оп", true));
        assert!(typed("я ", RU).spell_target_from(2).is_none());
    }

    #[test]
    fn replace_word_keeps_tail() {
        let mut b = typed("я создал преокт, ", RU);
        let (a, e, ..) = b.spell_target().unwrap();
        assert!(b.replace_word(a, e, "проект"));
        let s: String = b.chars.iter().map(Ch::render).collect();
        assert_eq!(s, "я создал проект, ");
        let mut b = typed("в магазн ", RU);
        let (a, e, ..) = b.spell_target().unwrap();
        assert!(b.replace_word(a, e, "магазин"));
        let s: String = b.chars.iter().map(Ch::render).collect();
        assert_eq!(s, "в магазин ");
        // слово помечено: модель раскладки его больше не тронет
        assert!(b.seen.iter().any(|w| w.start == 2 && w.done));
    }

    #[test]
    fn replace_word_splits_in_two() {
        let mut b = typed("я тутже ", RU);
        let (a, e, ..) = b.spell_target().unwrap();
        assert!(b.replace_word(a, e, "тут же"));
        let s: String = b.chars.iter().map(Ch::render).collect();
        assert_eq!(s, "я тут же ");
        // обе части разбивки помечены
        assert!(b.seen.iter().any(|w| w.start == 2 && w.done));
        assert!(b.seen.iter().any(|w| w.start == 6 && w.done));
    }
}
