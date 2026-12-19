//! Deterministic port of skills/style_bank.py. Patterns in the reference
//! Markdown are data. Only our own regex syntax can enter a matcher.
use super::*;
use crate::skills;
use regex::Regex;
use std::{collections::HashMap, sync::{Arc, LazyLock}};

static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new("[A-Za-z][A-Za-z'-]*").unwrap());
static TOK: LazyLock<Regex> = LazyLock::new(|| Regex::new("[A-Za-z][A-Za-z'-]*|,").unwrap());
static REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[\d+\]|^\d+\.\s+[A-Z][a-z]+,\s").unwrap());
static ABBR: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)\b(et al|figs?|eqs?|refs?|e\.g|i\.e|vs|approx|ca|cf|nos?|sect?|tab|dr|prof|wt|vol|resp|min|max|ch|al|st|mt|jr|sr|inc|ltd|co|viz|etc)\.$").unwrap());
static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[.!?]["')\]]* "#).unwrap());
static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]]*\]|\.\.\.|…|~?\b[A-Z]\b").unwrap());
static MULTI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.?!]\s+[A-Z]").unwrap());
static INLINE: LazyLock<Regex> = LazyLock::new(|| Regex::new("\x60([^\x60]+)\x60").unwrap());
static CHOICES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z/]+[,.;:]?$").unwrap());

fn sentences(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut lines = vec![];
    for line in text.lines().map(str::trim).chain([""]) {
        if !line.is_empty() {
            if !line.starts_with('#') && !REF.is_match(line) { lines.push(line); }
            continue;
        }
        if lines.is_empty() { continue; }
        let para = lines.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
        lines.clear();
        let para = ["- ","* ","• "].iter().find_map(|b| para.strip_prefix(b)).unwrap_or(&para);
        let mut start = 0;
        let mut accept = |s: &str| {
            if s.split_whitespace().take(4).count() == 4 { out.push(s.to_owned()); }
        };
        for m in BREAK.find_iter(para) {
            let end = m.start()+1;
            let next = para[m.end()..].trim_start_matches(['"','\'','(','[']);
            if next.starts_with(|c:char| c.is_ascii_uppercase() || c.is_ascii_digit())
                && !ABBR.is_match(&para[..end]) {
                accept(&para[start..end]);
                start = m.end();
            }
        }
        accept(&para[start..]);
    }
    out
}

fn literal(s: &str) -> String {
    s.split(' ').map(|word| {
        if word.contains('/') && CHOICES.is_match(word) {
            let base = word.trim_end_matches([',','.',';',':']);
            format!("(?:{}){}",base.split('/').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("|"),
                regex::escape(&word[base.len()..]))
        } else { regex::escape(word) }
    }).collect::<Vec<_>>().join(" ")
}

struct Frame {
    card: usize,
    pattern: String,
    rank: (usize,bool),
    regex: Regex,
}
fn compile(pattern: &str, card: usize) -> WResult<Option<Frame>> {
    if MULTI.is_match(pattern.trim_end_matches('.')) { return Ok(None); }
    let p = pattern.trim();
    let p = p.strip_suffix(['.',';',':']).unwrap_or(p);
    let anchored = p.starts_with(char::is_uppercase) && !SLOT.find(p).is_some_and(|s| s.start()==0);
    let mut body = String::from(if anchored {r"(?i)^"} else {r"(?i)(?:^|\b)"});
    let (mut score,mut pos) = (0,0);
    for slot in SLOT.find_iter(p) {
        let run = &p[pos..slot.start()];
        score += run.trim().chars().count();
        body += &literal(run);
        body += "(.+?)";
        pos = slot.end();
    }
    score += p[pos..].trim().chars().count();
    if score < 4 { return Ok(None); }
    body += &literal(&p[pos..]);
    let regex = Regex::new(&body).map_err(|_| WError::bad("Could not compile a phrase pattern."))?;
    Ok(Some(Frame{card,pattern:pattern.into(),rank:(score,anchored),regex}))
}

struct Pack {
    cards: Vec<Value>,
    frames: Vec<Frame>,
    budget: Vec<(String,f64,String,Regex)>,
}

fn parse(md: &str) -> WResult<Pack> {
    let mut pack = Pack {cards:vec![],frames:vec![],budget:vec![]};
    let quote = Regex::new(r#"^>\s*"(.+?)"\s*—\s*([A-Za-z0-9-]+)(?:,\s*(.+))?$"#).unwrap();
    for section in md.split("\n## ").skip(1) {
        let Some((sec,body)) = section.split_once('\n') else { continue };
        let sec = sec.trim();
        if sec.starts_with("0.") {
            for line in body.lines().filter(|s| s.starts_with('|')) {
                let cells: Vec<_> = line.trim_matches('|').split('|').map(str::trim).collect();
                if cells.len()!=3 { continue; }
                let Ok(rate) = cells[1].trim_matches('*').split_whitespace().next().unwrap_or("").parse::<f64>() else { continue };
                let label = cells[0].replace('\x60',"");
                let marker = if label.contains("em dash") { "—".into() }
                    else if label.contains("semicolon") { ";".into() }
                    else { format!(r"(?i)\b(?:{})\b",label.split('/').map(|t|regex::escape(t.trim())).collect::<Vec<_>>().join("|")) };
                let re = Regex::new(&marker).map_err(|_|WError::bad("Invalid connective marker."))?;
                pack.budget.push((label,rate,cells[2].into(),re));
            }
            continue;
        }
        let body = format!("\n{body}");
        for (i,block) in body.split("\n### ").enumerate() {
            let (label,content) = if i==0 { (sec.split_once(". ").map_or(sec,|(_,s)|s),block) }
                else { block.split_once('\n').unwrap_or((block,"")) };
            let (mut patterns,mut examples,mut bullets,mut notes) = (vec![],vec![],vec![],vec![]);
            for line in content.lines().map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(cap) = quote.captures(line) {
                    examples.push(json!({"text":&cap[1],"source":&cap[2],"section":cap.get(3).map(|m|m.as_str())}));
                } else if i==0 && line.starts_with("- ") {
                    bullets.push(&line[2..]);
                } else if !line.starts_with("---") && !line.starts_with(['|','#']) {
                    let spans: Vec<_> = INLINE.captures_iter(line).map(|m|m.get(1).unwrap().as_str()).collect();
                    let outside = INLINE.replace_all(line,"");
                    let pattern_line = line.starts_with('\x60') && !spans.is_empty() &&
                        (outside.chars().all(|ch|"/ ,.;()…".contains(ch)) ||
                         spans.iter().map(|s|s.chars().count()).sum::<usize>()*4 > line.chars().count()*3);
                    if i==0 || pattern_line {
                        patterns.extend(spans.into_iter().filter(|p|p.chars().count()>3));
                    }
                    if i==0 || !pattern_line { notes.push(line); }
                }
            }
            if i==0 && examples.is_empty() && bullets.is_empty() { continue; }
            for pattern in &patterns {
                if let Some(frame) = compile(pattern,pack.cards.len())? { pack.frames.push(frame); }
            }
            pack.cards.push(json!({"sec":sec,"move":label.trim(),"patterns":patterns,"corpus":examples,
                "note":notes.join(" "),"bullets":bullets,"yours":[]}));
        }
    }
    // Stable sorting preserves source order when two frames have equal specificity.
    pack.frames.sort_by_key(|f| std::cmp::Reverse(f.rank));
    Ok(pack)
}

// Cache compiled reference patterns only. Personal writing never enters this cache.
fn reference(paths: &Paths) -> WResult<Arc<Pack>> {
    static CACHE: Mutex<Option<(String,Arc<Pack>)>> = Mutex::new(None);
    let path = skills::skill_dir(paths,skills::DEFAULT_SKILL).join("references/phrase-bank.md");
    let md = if path.try_exists()? { fs::read_to_string(path)? } else { String::new() };
    let revision = content_revision(&md);
    let mut cache = CACHE.lock().map_err(|_|WError::bad("Reopen the phrase bank."))?;
    if let Some((hash,pack)) = cache.as_ref() {
        if hash==&revision { return Ok(pack.clone()); }
    }
    let pack = Arc::new(parse(&md)?);
    *cache = Some((revision,pack.clone()));
    Ok(pack)
}

fn sentence_id(text: &str) -> String {
    // Legacy phrase identifiers are the first twelve SHA-1 hex digits.
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let hash = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY,normalized.as_bytes());
    hash.as_ref()[..6].iter().map(|b|format!("{b:02x}")).collect()
}

fn parts(text: &str, captures: regex::Captures<'_>) -> Vec<Value> {
    let full = captures.get(0).unwrap();
    let mut out = Vec::new();
    let mut pos = full.start();
    if pos>0 { out.push(json!([&text[..pos],true])); }
    for slot in captures.iter().skip(1).flatten() {
        if pos<slot.start() { out.push(json!([&text[pos..slot.start()],false])); }
        out.push(json!([slot.as_str(),true]));
        pos = slot.end();
    }
    if pos<full.end() { out.push(json!([&text[pos..full.end()],false])); }
    if full.end()<text.len() { out.push(json!([&text[full.end()..],true])); }
    out
}

pub(super) fn build(paths: &Paths, hidden: &BTreeSet<String>) -> WResult<Value> {
    let pack = reference(paths)?;
    let mut cards = pack.cards.clone();
    let mut samples = vec![];
    let (mut words,mut total,mut matched,mut prose) = (0usize,0usize,0usize,0usize);
    let mut counts = vec![0usize;pack.budget.len()];
    let mut starts = Vec::<Value>::new();
    let mut positions = HashMap::<String,usize>::new();
    for sample in files(paths)? {
        let text = read(&sample)?;
        let word_count = WORD.find_iter(&text).count();
        words += word_count;
        let lines = sentences(&text);
        total += lines.len();
        let before = matched;
        for (count,(_,_,_,marker)) in counts.iter_mut().zip(&pack.budget) {
            *count += marker.find_iter(&text).count();
        }
        for sentence in &lines {
            prose += WORD.find_iter(sentence).count();
            let tokens: Vec<_> = TOK.find_iter(sentence).take(3).map(|m|m.as_str()).collect();
            if tokens.len()==3 && tokens.iter().any(|s| !["the","a","an","this","these","it","in","of","for","to","and","as",","].contains(&s.to_lowercase().as_str())) {
                let opener = tokens.join(" ").replace(" ,",",");
                let idx = *positions.entry(opener.to_lowercase()).or_insert_with(|| {
                    starts.push(json!({"opener":opener,"count":0,"example":sentence,"sample":sample.id}));
                    starts.len()-1
                });
                starts[idx]["count"] = json!(starts[idx]["count"].as_u64().unwrap()+1);
            }
            let id = sentence_id(sentence);
            if hidden.contains(&id) { continue; }
            for f in &pack.frames {
                if let Some(caps) = f.regex.captures(sentence) {
                    cards[f.card]["yours"].as_array_mut().unwrap().push(json!({
                        "id":id,"text":sentence,"sample":sample.id,"pattern":f.pattern,"parts":parts(sentence,caps)
                    }));
                    matched += 1;
                    break;
                }
            }
        }
        samples.push(json!({"id":sample.id,"words":word_count,"sentences":lines.len(),"matched":matched-before}));
    }
    starts.retain(|s|s["count"].as_u64().unwrap()>=2);
    starts.sort_by_key(|s| std::cmp::Reverse(s["count"].as_u64()));
    starts.truncate(40);
    let mut rates = vec![];
    if words>0 {
        for (n,(label,rate,note,_)) in counts.iter().zip(&pack.budget) {
            let per_k = (*n as f64*100000.0/words as f64).round_ties_even()/100.0;
            let status = if *n==0 {"unused"} else if *n>=2 && per_k>(rate*2.0).max(0.3) {"over"} else {"ok"};
            rates.push(json!({"marker":label,"count":n,"corpus_per_k":rate,"yours_per_k":per_k,"status":status,"note":note}));
        }
    }
    let moves:Vec<_> = cards.iter().filter(|m|m["yours"].as_array().is_some_and(|v|!v.is_empty())).collect();
    Ok(json!({"version":2,"skill":skills::DEFAULT_SKILL,"samples":samples,"moves":moves,"cards":cards,
        "openers":starts,"connectives":rates,"stats":{"words":words,"sentences":total,"matched":matched,
        "mean_sentence_words":(prose as f64*10.0/total.max(1) as f64).round_ties_even()/10.0,"hidden":hidden.len()}}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_pack_and_scientific_sentence_boundaries() {
        let md=include_str!("../../../../../Local_Rag/rag/skills/nanobubble-paper-writer/references/phrase-bank.md");
        let pack=parse(md).unwrap();
        assert_eq!((pack.frames.len(),pack.cards.len(),pack.budget.len()),(151,39,16));
        assert_eq!(pack.cards.iter().map(|c|c["corpus"].as_array().unwrap().len()).sum::<usize>(),165);
        // SHA-256 of the ordered sentence ID, move and frame triples from
        // latest@6021832 skills.style_bank over the full reference corpus.
        let corpus = pack.cards.iter().flat_map(|c|c["corpus"].as_array().unwrap())
            .map(|e|e["text"].as_str().unwrap()).collect::<Vec<_>>().join("\n\n");
        let hits: Vec<_> = sentences(&corpus).iter().map(|s| {
            let id = sentence_id(s);
            match pack.frames.iter().find(|f|f.regex.is_match(s)) {
                Some(f) => format!("{id}|{}|{}",pack.cards[f.card]["move"].as_str().unwrap(),f.pattern),
                None => format!("{id}|"),
            }
        }).collect();
        assert_eq!(hits.len(),165);
        assert_eq!(content_revision(&hits.join("\n")),"4c48c689aa4636fc417871ccc82350a96cf851f61793d493b3adcdf33aea1fcc");
        assert_eq!(sentence_id("Thus, the sample was stable."),"6b2ef2429e94");
        let lines=sentences("# Heading\n\nSee Fig. 2 for a comparison. Thus, the sample was stable.\n[1] Cited work not a sample.");
        assert_eq!(lines,["See Fig. 2 for a comparison.","Thus, the sample was stable."]);
        let f=pack.frames.iter().find(|f|f.regex.is_match(&lines[1])).unwrap();
        assert_eq!(pack.cards[f.card]["move"],"Inference");
    }
}
