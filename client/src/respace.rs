//! Пробел не на месте: «им огу» → «и могу», «обычно м» → «обычном».

use crate::spell::Dict;

/// Столько последних слов пересобираем.
pub const WINDOW: usize = 4;
/// На столько букв пробел мог съехать.
const SHIFT: isize = 2;
/// Вариантов на один вопрос языковой модели.
const MAX: usize = 7;
/// Соперников-исправлений на одно редкое слово.
const RIVALS: usize = 4;
/// Реже этого — слово могло быть опечаткой.
const RARE: u32 = 1000;
/// Наименьшая частота нового слова по длине.
const SHORT_MIN: u32 = 8000;
const FOUR_MIN: u32 = 300;
const FIVE_MIN: u32 = 100;
const LONG_MIN: u32 = 30;
/// С такой уверенности пробелы переставляем.
pub const MIN_P: f32 = 0.9;
/// На отправке правку не отменить: только наверняка.
pub const SEND_P: f32 = 0.99;

fn fits(len: usize, weight: u32) -> bool {
    match len {
        1 => weight > 0,
        2 | 3 => weight >= SHORT_MIN,
        4 => weight >= FOUR_MIN,
        5 => weight >= FIVE_MIN,
        _ => weight >= LONG_MIN,
    }
}

/// Каждую границу сдвигаем или убираем.
fn layouts(cuts: &[usize], len: usize, from: usize, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    let Some((&c, rest)) = cuts.split_first() else {
        out.push(cur.clone());
        return;
    };
    // границы нет: слова слились
    layouts(rest, len, from, cur, out);
    for d in -SHIFT..=SHIFT {
        let p = c as isize + d;
        if p > from as isize && p < len as isize {
            cur.push(p as usize);
            layouts(rest, len, p as usize, cur, out);
            cur.pop();
        }
    }
}

fn spans(cuts: &[usize], len: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::with_capacity(cuts.len() + 1);
    let mut a = 0;
    for &c in cuts.iter().chain(std::iter::once(&len)) {
        out.push((a, c));
        a = c;
    }
    out
}

/// Те же буквы с другими пробелами, крепкие первыми.
/// Новые слова частотнее слабейшего из заменённых; own — слова из списков.
pub fn variants(d: &Dict, words: &[String], own: impl Fn(&str) -> bool) -> Vec<Vec<String>> {
    if words.len() < 2 {
        return Vec::new();
    }
    let letters: Vec<char> = words.iter().flat_map(|w| w.chars()).collect();
    let len = letters.len();
    let mut cuts = Vec::new();
    let mut n = 0;
    for w in &words[..words.len() - 1] {
        n += w.chars().count();
        cuts.push(n);
    }
    let text = |&(a, b): &(usize, usize)| letters[a..b].iter().collect::<String>();
    let weight = |s: &(usize, usize)| {
        let w = text(s).to_lowercase();
        if own(&w) { u32::MAX } else { d.weight(&w) }
    };
    let old = spans(&cuts, len);
    let mut all = Vec::new();
    layouts(&cuts, len, 0, &mut Vec::new(), &mut all);
    // одна расстановка получается разными путями
    all.sort();
    all.dedup();
    let mut found: Vec<(u32, Vec<String>)> = Vec::new();
    for c in all.into_iter().filter(|c| *c != cuts) {
        let new = spans(&c, len);
        let gone: Vec<&(usize, usize)> = old.iter().filter(|s| !new.contains(s)).collect();
        // «сохрани в» — не «сохранив»: пробел перед предлогом на месте
        let frozen = old.windows(2).any(|w| {
            let (prev, one) = (w[0], w[1]);
            one.1 - one.0 == 1 && weight(&one) > 0 && weight(&prev) > 0 && !c.contains(&one.0)
        });
        if frozen {
            continue;
        }
        let weak = gone.iter().map(|s| weight(s)).min().unwrap_or(0);
        let mut least = u32::MAX;
        let ok = new.iter().filter(|s| !old.contains(s)).all(|s| {
            let w = weight(s);
            least = least.min(w);
            fits(s.1 - s.0, w) && w > weak
        });
        if ok {
            found.push((least, new.iter().map(text).collect()));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.len().cmp(&b.1.len())));
    found.truncate(MAX);
    found.into_iter().map(|(_, v)| v).collect()
}

/// Тот же хвост с исправленным не-словом: с ними перестановка спорит.
pub fn rivals(d: &Dict, words: &[String]) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    // два самых редких слова хвоста
    let mut weak: Vec<(u32, usize)> = words
        .iter()
        .enumerate()
        .filter(|(_, w)| w.chars().count() >= 3 && **w == w.to_lowercase())
        .map(|(i, w)| (d.weight(w), i))
        .filter(|&(f, _)| f < RARE)
        .collect();
    weak.sort_unstable();
    for &(_, i) in weak.iter().take(2) {
        let low = &words[i];
        for c in d.candidates_opt(low, false).into_iter().take(RIVALS) {
            let mut v = words.to_vec();
            v.splice(i..=i, c.split(' ').map(String::from));
            out.push(v);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict() -> Dict {
        let dir = std::env::temp_dir().join(format!("antipunto-respace-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("ru.tsv");
        let words = "и\t900000\nсохрани\t98\nсохранив\t270\nчитаю\t900\nсчитаю\t3400\nс\t800000\nошибку\t1100\nили\t150000\nсам\t60000\nилии\t91\nя\t500000\nим\t39000\nогу\t47\nмогу\t25000\nобычно\t18000\nобычном\t500\nм\t57000\n\
                     так\t220000\nже\t150000\nтакже\t97000\nпол\t7000\nполе\t6600\nтанки\t900\nгрохотали\t40\n\
                     тали\t36\nрохо\t16\nв\t900000\nней\t19000\nвне\t3500\nй\t36000\n";
        std::fs::write(&path, words).unwrap();
        let d = Dict::load(&path, true).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        d
    }

    fn vars(d: &Dict, s: &str) -> Vec<String> {
        let words: Vec<String> = s.split(' ').map(String::from).collect();
        variants(d, &words, |_| false).into_iter().map(|v| v.join(" ")).collect()
    }

    #[test]
    fn space_moves_and_joins() {
        let d = dict();
        assert_eq!(vars(&d, "им огу"), ["и могу"]);
        assert_eq!(vars(&d, "обычно м"), ["обычном"]);
        assert_eq!(vars(&d, "вне й"), ["в ней"]);
        // регистр остаётся при буквах
        assert_eq!(vars(&d, "Им огу"), ["И могу"]);
        assert!(vars(&d, "пол етанкиг рохо тали").contains(&"поле танки грохотали".to_string()));
        // без повторов
        assert_eq!(vars(&d, "я им огу"), ["я и могу"]);
        assert_eq!(vars(&d, "с читаю"), ["считаю"]);
        assert_eq!(vars(&d, "ошибк у"), ["ошибку"]);
    }

    #[test]
    fn misspelled_word_gets_rivals() {
        let d = dict();
        let words: Vec<String> = "или исам".split(' ').map(String::from).collect();
        let r: Vec<String> = rivals(&d, &words).into_iter().map(|v| v.join(" ")).collect();
        assert!(r.contains(&"или сам".to_string()), "{r:?}");
        assert!(rivals(&d, &["им".to_string(), "могу".to_string()]).is_empty());
    }

    #[test]
    fn strong_words_stay() {
        let d = dict();
        // оба слова частые: слияние реже слабейшего
        assert!(vars(&d, "так же").is_empty());
        assert!(vars(&d, "я могу").is_empty());
        // пробел между словом и предлогом не трогаем
        assert!(vars(&d, "сохрани в").is_empty());
        assert!(vars(&d, "пол я").is_empty());
        assert!(vars(&d, "могу").is_empty());
        // слово из списков не трогаем
        let words = ["им".to_string(), "огу".to_string()];
        assert!(variants(&d, &words, |w| w == "огу").is_empty());
    }
}
