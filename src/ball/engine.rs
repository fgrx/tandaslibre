use super::*;
const CYCLE: [usize; 6] = [0, 0, 1, 0, 0, 2];

pub(super) fn advance(next: usize, g: Option<usize>) -> usize {
    match g {
        Some(1) => 3,
        Some(2) => 0,
        Some(0) => match next {
            0 => 1,
            1 => 2,
            3 => 4,
            4 => 5,
            _ => 1,
        },
        _ => next,
    }
}
fn cum(t: &Song) -> bool {
    t.genre == 0
        && (t.title.starts_with("lacumparsita")
            || matches!(t.title.as_str(), "cumparsita" | "sisupieraslacumparsita"))
}
fn same_song(a: &Song, b: &Song) -> bool {
    a.path == b.path || (!a.title.is_empty() && a.title == b.title)
}
fn trim(ids: &mut Vec<i64>, songs: &HashMap<i64, Song>, size: usize) {
    while ids.len() > size {
        let mid = ids.len() - 1;
        let rated = ids.iter().map(|id| songs[id].rating).filter(|v| *v != 0);
        let distinguish = rated.clone().min() != rated.max();
        let i = (0..ids.len())
            .min_by_key(|&i| {
                let t = &songs[&ids[i]];
                (
                    cum(t),
                    if !distinguish || t.rating == 0 {
                        6
                    } else {
                        t.rating
                    },
                    (i * 2).abs_diff(mid),
                )
            })
            .unwrap();
        ids.remove(i);
    }
}
fn stage(a: &Song, b: &Song) -> i32 {
    if a.instrumental != b.instrumental {
        4
    } else if a.voice != b.voice {
        3
    } else if a.bpm != 0 && b.bpm != 0 && a.bpm.abs_diff(b.bpm) > 12 {
        2
    } else if a.year != 0 && b.year != 0 && a.year.abs_diff(b.year) > 4 {
        1
    } else {
        0
    }
}
fn phase(plan: &Plan, progress: f64, extension: bool) -> &Phase {
    let position = if !extension {
        progress
    } else if plan.closing {
        0.75 + 0.25 * progress
    } else {
        0.35 + 0.39 * progress
    };
    let mut total = 0;
    for ph in &plan.phases {
        total += ph.share;
        if position * 100. < total as f64 {
            return ph;
        }
    }
    plan.phases.last().unwrap()
}
struct Choice {
    ids: Vec<i64>,
    eq: Option<[i8; 3]>,
    saved: bool,
    level: i32,
    coherence: i32,
    score: i32,
}
struct Round<'a> {
    context: Option<Recent>,
    p: &'a Plan,
    pool: &'a Pool,
    ph: &'a Phase,
    counts: [i32; 4],
    energy: i32,
    allow_late: bool,
    finale: bool,
}
impl Round<'_> {
    fn weight(&self, t: &Song) -> i32 {
        let a = t.traits;
        let ph = self.ph;
        let contrast = if let Some(recent) = self.context {
            (a[2] - a[1]) * recent.balance.signum()
        } else if self.pool.last[1] > self.pool.last[2] {
            a[2] - a[1]
        } else {
            a[1] - a[2]
        };
        let style = match ph.style {
            1..=4 => a[ph.style] - 3,
            5 => a[5] - a[6],
            _ => 0,
        };
        let known = (self.p.classics + ph.classics - 100).clamp(-50, 50);
        let (contrast_weight, energy_weight) = if self.context.is_some() {
            (12, 24)
        } else {
            (6, 9)
        };
        contrast * contrast_weight + style * 7 - (a[0] - self.energy).abs() * energy_weight
            + known * (t.pop - 3) / 4
            + if self.p.prefer { t.rating * 4 } else { 0 }
            + if ph.voice == 0 || t.instrumental == (ph.voice == 1) {
                6
            } else {
                0
            }
    }
    fn choose(&self, reserved: &HashSet<i64>) -> Option<Choice> {
        self.choose_excluding(reserved, None)
    }
    fn choose_excluding(
        &self,
        reserved: &HashSet<i64>,
        seen: Option<&[Vec<i64>]>,
    ) -> Option<Choice> {
        let pool = self.pool;
        let genre = if self.finale { 0 } else { CYCLE[pool.next] };
        let size = self.p.sizes[genre];
        let songs = &pool.songs;
        let in_phase = |t: &Song| {
            t.year >= self.ph.from && (self.ph.to == 0 || (t.year != 0 && t.year <= self.ph.to))
        };
        // Vary the order of ranks without accumulating drift: each round
        // recalculates the deficit from the actual number of tandas played.
        // Share the draw across a rank so a larger catalogue gets no extra votes.
        let rank_bias: [i32; 4] = std::array::from_fn(|_| fastrand::i32(0..40));
        let position = pool.recent.len();
        let opening_repeats = |orch: i64| {
            if self.finale || position >= OPENING_LEN {
                return 0;
            }
            // Newest opening first. If all orchestras have been used,
            // prefer one that played at a different position.
            pool.openings
                .iter()
                .take(OPENING_HISTORY)
                .fold(0, |n, ids| {
                    n * 4
                        + 2 * i32::from(ids.contains(&orch))
                        + i32::from(ids.get(position) == Some(&orch))
                })
        };
        // For one-off suggestions, rotate orchestras independently of the
        // number of saved tandas or possible combinations for each orchestra.
        let mut last_offered = HashMap::new();
        for (index, ids) in seen.unwrap_or_default().iter().enumerate() {
            if let Some(song) = ids.first().and_then(|id| songs.get(id)) {
                last_offered.insert(song.orch, index + 1);
            }
        }
        let mut orchestra_bias = HashMap::new();
        let mut best: Option<Choice> = None;
        let mut consider = |ids: Vec<i64>, saved: bool, eq| {
            let size = if saved && seen.is_some() {
                ids.len()
            } else {
                size
            };
            if size == 0
                || ids.len() != size
                || seen.is_some_and(|sets| {
                    sets.iter()
                        .any(|set| set.len() == size && ids.iter().all(|id| set.contains(id)))
                })
            {
                return;
            }
            let t = &songs[&ids[0]];
            if (!self.allow_late && pool.second_half.contains(&t.orch))
                || t.genre != genre
                || self.finale != cum(&songs[ids.last().unwrap()])
            {
                return;
            }
            let mut level = 0;
            let mut score = 0;
            for (i, id) in ids.iter().enumerate() {
                let a = &songs[id];
                if a.orch != t.orch || a.genre != genre || (cum(a) && i + 1 != size) {
                    return;
                }
                score += self.weight(a);
                for prev in &ids[..i] {
                    let b = &songs[prev];
                    if same_song(a, b) {
                        return;
                    }
                    level = level.max(stage(a, b));
                }
            }
            score /= size as i32;
            let coherence = level;
            let deficit = self.p.ranks[t.rank] * (self.counts.iter().sum::<i32>() + 1)
                - self.counts[t.rank] * 100;
            if let Some((distance, (_, voice, year))) = pool
                .recent
                .iter()
                .rev()
                .enumerate()
                .find(|(_, r)| r.0 == t.orch)
            {
                if distance < 6 {
                    level = 5;
                    score -= 30 * (6 - distance) as i32;
                }
                if t.voice == *voice && t.year.abs_diff(*year) < 5 {
                    score -= 24;
                }
            }
            if self.p.ranks[t.rank] == 0 {
                level = 6;
            }
            // Let comparable tandas trade places, keeping spacing, source
            // and coherence ahead of the randomized musical score.
            score += (deficit + rank_bias[t.rank]) * 3 + fastrand::i32(0..48);
            if seen.is_some() {
                score += *orchestra_bias
                    .entry(t.orch)
                    .or_insert_with(|| fastrand::i32(0..100));
            }
            // Exhaust well-spaced saved tandas before composing new ones.
            let priority = |level: i32, saved: bool, coherence: i32, orch, score: i32| {
                (
                    level.max(4),
                    !saved,
                    last_offered.get(&orch).copied().unwrap_or_default(),
                    coherence,
                    opening_repeats(orch),
                    -score,
                )
            };
            if best.as_ref().is_none_or(|b| {
                priority(level, saved, coherence, t.orch, score)
                    < priority(
                        b.level,
                        b.saved,
                        b.coherence,
                        songs[&b.ids[0]].orch,
                        b.score,
                    )
            }) {
                best = Some(Choice {
                    ids,
                    eq,
                    saved,
                    level,
                    coherence,
                    score,
                });
            }
        };
        for src in &pool.saved {
            if (seen.is_none() && src.ids.len() < size)
                || !src.ids.iter().all(|i| songs.get(i).is_some_and(in_phase))
            {
                continue;
            }
            let mut ids = src.ids.clone();
            if seen.is_none() {
                trim(&mut ids, songs, size);
            }
            if !self.finale && ids.iter().any(|id| reserved.contains(id)) {
                continue;
            }
            consider(ids, true, src.eq);
        }
        if self.p.mode != 1 {
            let mut groups: HashMap<i64, Vec<&Song>> = HashMap::new();
            for t in songs.values().filter(|t| {
                t.genre == genre
                    && in_phase(t)
                    && (self.allow_late || !pool.second_half.contains(&t.orch))
                    && (self.finale || (!cum(t) && !reserved.contains(&t.id)))
            }) {
                groups.entry(t.orch).or_default().push(t);
            }
            for mut group in groups.into_values().filter(|g| g.len() >= size) {
                group.sort_by_cached_key(|t| -(self.weight(t) + fastrand::i32(0..32)));
                let anchors: Vec<_> = group
                    .iter()
                    .copied()
                    .filter(|a| cum(a) == self.finale)
                    .take(16)
                    .collect();
                for anchor in anchors {
                    let mut selected = vec![anchor];
                    for limit in 0..=4 {
                        for &t in &group {
                            if selected.len() == size {
                                break;
                            }
                            if !cum(t)
                                && selected
                                    .iter()
                                    .all(|a| !same_song(a, t) && stage(a, t) <= limit)
                            {
                                selected.push(t);
                            }
                        }
                        if selected.len() == size {
                            break;
                        }
                    }
                    if selected.len() != size {
                        continue;
                    }
                    selected.sort_by_key(|t| -(t.rating + t.pop));
                    let last = if self.finale {
                        selected.iter().position(|t| cum(t)).unwrap()
                    } else {
                        1
                    };
                    let end = selected.remove(last);
                    selected.push(end);
                    consider(selected.iter().map(|t| t.id).collect(), false, None);
                }
            }
        }
        best
    }
}
#[derive(Clone, Copy)]
struct Recent {
    count: usize,
    balance: i32,
    energy: i32,
    target: i32,
    sustained: i32,
}

impl Recent {
    fn new(history: &[Mood], phase_energy: i32) -> Option<Self> {
        let history = &history[history.len().saturating_sub(5)..];
        let last = history.last()?;
        let mut total = 0;
        let mut energy = 0;
        let mut balance = 0;
        for (i, mood) in history.iter().enumerate() {
            let weight = i as i32 + 1;
            total += weight;
            energy += weight * mood.energy;
            balance += weight * mood.balance;
        }
        let energy = (energy + total / 2) / total;
        // After a sustained run, allow a breather or a gentle lift.
        // Otherwise move towards the phase without a sudden jump.
        let mut target = phase_energy.clamp(energy - 1, energy + 1);
        let mut sustained = 0;
        if history.len() >= 3 {
            let tail = &history[history.len() - 3..];
            if tail.iter().all(|m| m.energy >= 4) {
                sustained = 1;
                target = target.min(last.energy - 1);
            } else if tail.iter().all(|m| m.energy <= 2) {
                sustained = -1;
                target = target.max(last.energy + 1);
            }
        }
        Some(Self {
            count: history.len(),
            sustained,
            balance,
            energy,
            target: target.clamp(last.energy - 1, last.energy + 1).clamp(1, 5),
        })
    }

    fn explain(self, choice: Mood, l: Language) -> String {
        let n = self.count;
        let previous = self.energy;
        let current = choice.energy;
        let energy = if n == 1 {
            match l {
                Language::French => format!("Énergie estimée : {current}/5, contre {previous}/5 pour la tanda précédente."),
                Language::Spanish => format!("Energía estimada: {current}/5, frente a {previous}/5 en la tanda anterior."),
                Language::English => format!("Estimated energy: {current}/5, compared with {previous}/5 for the previous tanda."),
            }
        } else {
            match l {
                Language::French => format!("Énergie estimée : {current}/5, contre {previous}/5 en moyenne sur les {n} dernières tandas."),
                Language::Spanish => format!("Energía estimada: {current}/5, frente a una media de {previous}/5 en las últimas {n} tandas."),
                Language::English => format!("Estimated energy: {current}/5, compared with an average of {previous}/5 over the last {n} tandas."),
            }
        };
        let change = if self.sustained > 0 && current < previous {
            l.tr(
                "After three high-energy tandas, a chance to catch your breath.",
                "Après trois tandas intenses, une tanda plus calme pour souffler.",
                "Después de tres tandas intensas, una más tranquila para tomar aire.",
            )
        } else if self.sustained < 0 && current > previous {
            l.tr(
                "After three quiet tandas, a lift in energy.",
                "Après trois tandas calmes, une tanda plus énergique pour relancer la piste.",
                "Después de tres tandas tranquilas, una más enérgica para animar la pista.",
            )
        } else if self.balance > 0 && choice.balance < 0 {
            l.tr(
                "A melodic contrast to the recent rhythm.",
                "Une touche mélodique après un passage rythmé.",
                "Un contraste melódico después de un pasaje rítmico.",
            )
        } else if self.balance < 0 && choice.balance > 0 {
            l.tr(
                "A stronger beat after a melodic stretch.",
                "Un rythme plus marqué après un passage mélodique.",
                "Un ritmo más marcado después de un pasaje melódico.",
            )
        } else if current < previous {
            l.tr(
                "A chance to catch your breath.",
                "Une tanda plus calme pour souffler.",
                "Una tanda más tranquila para tomar aire.",
            )
        } else if current > previous {
            l.tr(
                "A lift in energy for the dancers.",
                "Une tanda plus énergique pour relancer la piste.",
                "Una tanda más enérgica para animar la pista.",
            )
        } else {
            l.tr(
                "Keeps the energy steady.",
                "Cette tanda garde le même niveau d’énergie.",
                "Esta tanda mantiene el nivel de energía.",
            )
        };
        format!("{change} {energy}")
    }
}

#[cfg(test)]
mod context_tests {
    use super::*;

    #[test]
    fn last_five_and_recency_define_contrast() {
        let rhythm = Mood {
            energy: 3,
            balance: 1,
        };
        let melody = Mood {
            energy: 3,
            balance: -1,
        };
        let history = [rhythm, rhythm, rhythm, rhythm, melody, melody];
        let recent = Recent::new(&history, 5).unwrap();
        assert_eq!(recent.count, 5);
        assert_eq!(recent.balance, 1 + 2 + 3 - 4 - 5);
        assert_eq!(recent.target, 4);
        assert!(recent
            .explain(rhythm, Language::French)
            .contains("passage mélodique"));
        assert!(Recent::new(&[], 3).is_none());
    }

    #[test]
    fn sustained_energy_changes_target_but_explanation_describes_actual_choice() {
        let high = Mood {
            energy: 4,
            balance: 0,
        };
        let low = Mood {
            energy: 2,
            balance: 0,
        };
        assert_eq!(Recent::new(&[high; 2], 5).unwrap().target, 5);
        let intense = Recent::new(&[high; 3], 5).unwrap();
        assert_eq!(intense.target, 3);
        assert!(intense
            .explain(low, Language::French)
            .contains("trois tandas intenses"));
        assert!(!intense.explain(high, Language::French).contains("souffler"));
        let calm = Recent::new(&[low; 3], 1).unwrap();
        assert_eq!(calm.target, 3);
        assert!(calm.explain(high, Language::French).contains("relancer"));
    }
}

pub(super) fn suggest(
    mut pool: Pool,
    p: &Plan,
    seen: &[Vec<i64>],
    l: Language,
) -> Result<suggestion::Preview, String> {
    let progress = pool.existing.as_secs_f64() / ((p.hours * 60 + p.minutes) * 60) as f64;
    let ph = phase(p, progress, false);
    let genre = ["Tango", l.tr("Vals", "Valse", "Vals"), "Milonga"][CYCLE[pool.next]];
    let context = Recent::new(&pool.moods, ph.energy);
    let energy = context.map_or(ph.energy, |recent| recent.target);
    loop {
        let round = Round {
            context,
            p,
            pool: &pool,
            ph,
            counts: pool.counts,
            energy,
            allow_late: progress >= 0.5,
            finale: false,
        };
        let Some(choice) = round.choose_excluding(&HashSet::new(), Some(seen)) else {
            return Err(format!(
                "{genre} · {}",
                l.tr(
                    "No other matching tanda. Try another source or select manually.",
                    "Aucune autre tanda compatible. Essaie l’autre source ou choisis manuellement.",
                    "No hay otra tanda compatible. Prueba otra fuente o elige manualmente."
                )
            ));
        };
        let mut time = Duration::ZERO;
        for id in &choice.ids {
            let t = &pool.songs[id];
            if let Some(d) = audio::local_file_available(&t.path)
                .then(|| duration(t))
                .flatten()
            {
                time += d;
            } else {
                pool.songs.remove(id);
            }
        }
        if choice.ids.iter().any(|id| !pool.songs.contains_key(id)) {
            continue;
        }
        let t = &pool.songs[&choice.ids[0]];
        let reason = match pool.next {
            0 if pool.recent.is_empty() => l.tr(
                "A tango to open the dance.",
                "Un tango pour ouvrir le bal.",
                "Un tango para abrir el baile.",
            ),
            0 => l.tr(
                "Back to tango after the milonga.",
                "Retour au tango après la milonga.",
                "Vuelta al tango después de la milonga.",
            ),
            1 => l.tr(
                "A second tango tanda before the vals.",
                "Une deuxième tanda de tango avant la valse.",
                "Una segunda tanda de tango antes del vals.",
            ),
            2 => l.tr(
                "After two tango tandas, it’s time for vals.",
                "Après deux tandas de tango, place à la valse.",
                "Después de dos tandas de tango, toca vals.",
            ),
            3 => l.tr(
                "Back to tango after the vals.",
                "Retour au tango après la valse.",
                "Vuelta al tango después del vals.",
            ),
            4 => l.tr(
                "A second tango tanda before the milonga.",
                "Une deuxième tanda de tango avant la milonga.",
                "Una segunda tanda de tango antes de la milonga.",
            ),
            _ => l.tr(
                "After two tango tandas, it’s time for milonga.",
                "Après deux tandas de tango, place à la milonga.",
                "Después de dos tandas de tango, toca milonga.",
            ),
        };
        let mood = Mood::average(choice.ids.iter().map(|id| pool.songs[id].traits));
        let mut reason = reason.to_owned();
        if let Some(recent) = context {
            reason.push(' ');
            reason.push_str(&recent.explain(mood, l));
            if pool.recent.iter().all(|r| r.0 != t.orch) {
                reason.push_str(l.tr(
                    " First appearance of this orchestra in the set.",
                    " C’est le premier passage de cet orchestre dans le bal.",
                    " Es la primera aparición de esta orquesta en el baile.",
                ));
            }
        } else {
            reason.push_str(&format!(
                " {} : {}/5.",
                l.tr("Estimated energy", "Énergie estimée", "Energía estimada"),
                mood.energy
            ));
        }
        return Ok(suggestion::Preview {
            ids: choice.ids,
            eq: choice.eq,
            time,
            heading: format!("{genre} · {}", t.name),
            reason,
        });
    }
}
fn duration(t: &Song) -> Option<Duration> {
    let source = audio::track_duration(&t.path)?;
    let d = audio::playback_duration(Some(source), None, t.start, t.end)?;
    (!d.is_zero()).then(|| d.div_f32(audio::speed_factor(t.speed)))
}
pub(super) fn generate(mut pool: Pool, p: &Plan, l: Language) -> Response {
    if !p.valid() {
        return Err(l
            .tr(
                "Check totals and dates",
                "Vérifie les totaux et les dates",
                "Revisa los totales y las fechas",
            )
            .into());
    }
    let target = Duration::from_secs((p.hours * 3600 + p.minutes * 60) as u64);
    let lifetime = pool.lifetime.take();
    let check = || {
        if lifetime.as_ref().is_some_and(|w| w.strong_count() == 0) {
            Err(l.cancel().to_string())
        } else {
            Ok(())
        }
    };
    // Stat paths off the UI thread, once, including libraries on removable disks.
    pool.songs
        .retain(|_, t| audio::local_file_available(&t.path));
    pool.cortinas
        .retain(|(_, path, _)| audio::local_file_available(path));
    let can_retry = pool
        .songs
        .values()
        .any(|t| pool.second_half.contains(&t.orch));
    let mut times = HashMap::new();
    let mut known_files = std::mem::take(&mut pool.known_files);
    let mut minimum = target;
    // Whole tandas and the closing cycle can move the midpoint. Replan
    // against the longer duration if a restricted tanda would start too soon.
    loop {
        check()?;
        let mut backup = can_retry.then(|| pool.clone());
        let (mut output, elapsed, first_late) =
            plan_ball(&mut pool, p, l, target, minimum, &mut times, &check)?;
        if first_late.is_some_and(|start| pool.existing + start * 2 < elapsed) {
            pool = backup.take().unwrap();
            minimum = elapsed;
            continue;
        }
        for item in &mut output.items {
            check()?;
            if known_files.insert(item.path.clone()) {
                item.fingerprint = crate::library_repair::fingerprint(&item.path);
            }
        }
        return Ok(output);
    }
}

fn plan_ball(
    pool: &mut Pool,
    p: &Plan,
    l: Language,
    target: Duration,
    minimum: Duration,
    times: &mut HashMap<i64, Duration>,
    check: &impl Fn() -> Result<(), String>,
) -> Result<(Output, Duration, Option<Duration>), String> {
    let extension = !pool.recent.is_empty();
    let initial = pool.last[0];
    let mut elapsed = Duration::ZERO;
    let mut first_late = None;
    let mut counts = [0; 4];
    let mut items = vec![];
    let mut report = vec![];
    fastrand::shuffle(&mut pool.cortinas);
    let mut paths = HashSet::new();
    let mut titles = HashSet::new();
    let mut finish = false;
    let mut regular = false;
    // Keep an eligible closing tanda available even when only one orchestra
    // has La Cumparsita and just enough matching recordings to accompany it.
    let mut reserved = HashSet::new();
    if p.finale {
        let ph = p.phases.last().unwrap();
        loop {
            check()?;
            let closing = Round {
                context: None,
                p,
                pool,
                ph,
                counts,
                energy: ph.energy,
                allow_late: true,
                finale: true,
            };
            let Some(choice) = closing.choose(&reserved) else {
                return Err(l
                    .tr(
                        "No eligible closing tanda with La Cumparsita",
                        "Aucune tanda finale admissible avec La Cumparsita",
                        "No hay tanda final válida con La Cumparsita",
                    )
                    .into());
            };
            let mut ok = true;
            for &id in &choice.ids {
                if let Some(d) = duration(&pool.songs[&id]) {
                    times.insert(id, d);
                } else {
                    pool.songs.remove(&id);
                    ok = false;
                }
            }
            if ok {
                for song in pool.songs.values() {
                    if choice.ids.iter().any(|id| same_song(song, &pool.songs[id])) {
                        reserved.insert(song.id);
                    }
                }
                break;
            }
        }
    }
    loop {
        check()?;
        let g = CYCLE[pool.next];
        let genre = [
            l.tr("Tango", "Tango", "Tango"),
            l.tr("Vals", "Valse", "Vals"),
            "Milonga",
        ][g];
        let gap = if pool.separator {
            Duration::from_secs(40)
        } else {
            Duration::ZERO
        };
        // The cortina may cross a phase boundary before the tanda starts.
        let progress = (elapsed + gap).as_secs_f64() / target.as_secs_f64();
        let ph = if finish {
            p.phases.last().unwrap()
        } else {
            phase(p, progress, extension)
        };
        let energy = if extension && !p.closing {
            initial
        } else {
            ph.energy
        };
        let round = Round {
            context: None,
            p,
            pool,
            ph,
            counts,
            energy,
            allow_late: pool.existing + (elapsed + gap) * 2 >= minimum,
            finale: finish,
        };
        let Some(choice) = round.choose(&reserved) else {
            if p.finale && g == 0 && !finish && !regular {
                finish = true;
                continue;
            }
            let why = if finish {
                l.tr(
                    "No eligible closing tanda with La Cumparsita",
                    "Aucune tanda finale admissible avec La Cumparsita",
                    "No hay tanda final válida con La Cumparsita",
                )
            } else {
                l.tr(
                    "No complete tanda without repeats. Check files, sources and filters",
                    "Tanda complète impossible sans doublon. Vérifie les fichiers, sources et filtres",
                    "No hay tanda completa sin repeticiones. Revisa archivos, fuentes y filtros",
                )
            };
            return Err(format!("{genre} · {why} ({} min)", elapsed.as_secs() / 60));
        };
        let mut length = gap;
        let mut invalid = false;
        for id in &choice.ids {
            if !times.contains_key(id) {
                if let Some(d) = duration(&pool.songs[id]) {
                    times.insert(*id, d);
                } else {
                    pool.songs.remove(id);
                    invalid = true;
                    continue;
                }
            }
            length += times[id];
        }
        if invalid {
            continue;
        }
        if p.finale && g == 0 && !finish && !regular && elapsed + length >= target {
            finish = true;
            continue;
        }
        if finish && elapsed + length < target {
            // A shorter closing tanda needs another cycle position first.
            finish = false;
            regular = true;
            continue;
        }
        if pool.separator {
            let Some((id, path, title)) =
                std::iter::from_fn(|| pool.cortinas.pop()).find(|(_, path, title)| {
                    !paths.contains(path)
                        && !titles.contains(title)
                        && choice
                            .ids
                            .iter()
                            .chain(&reserved)
                            .filter_map(|id| pool.songs.get(id))
                            .all(|t| t.path != *path && (title.is_empty() || t.title != *title))
                })
            else {
                return Err(l
                    .tr(
                        "Not enough distinct playable cortinas. Choose a larger playlist.",
                        "Pas assez de cortinas distinctes disponibles. Choisis une playlist plus fournie.",
                        "No hay suficientes cortinas distintas disponibles. Elige una lista más amplia.",
                    )
                    .into());
            };
            paths.insert(path.clone());
            if !title.is_empty() {
                titles.insert(title);
            }
            items.push(Item {
                id,
                path,
                start: false,
                eq: None,
                fingerprint: None,
            });
        }
        let t = &pool.songs[&choice.ids[0]];
        let reasons = [
            l.tr("All rules met", "Règles respectées", "Reglas cumplidas"),
            l.tr("Wider period", "Époque élargie", "Período ampliado"),
            l.tr("Wider tempo", "Tempo élargi", "Tempo ampliado"),
            l.tr("Several singers", "Plusieurs chanteurs", "Varios cantantes"),
            l.tr(
                "Mixed vocals",
                "Chant et instrumental",
                "Voz e instrumental",
            ),
            l.tr(
                "Closer orchestra repeat",
                "Orchestre rapproché",
                "Orquesta repetida antes",
            ),
            l.tr("Rank exception", "Exception de rang", "Excepción de rango"),
        ];
        let mut relax = [false; 7];
        for (i, id) in choice.ids.iter().enumerate() {
            let a = &pool.songs[id];
            for other in &choice.ids[..i] {
                let b = &pool.songs[other];
                relax[1] |= a.year != 0 && b.year != 0 && a.year.abs_diff(b.year) > 4;
                relax[2] |= a.bpm != 0 && b.bpm != 0 && a.bpm.abs_diff(b.bpm) > 12;
                relax[3] |= !a.instrumental && !b.instrumental && a.voice != b.voice;
                relax[4] |= a.instrumental != b.instrumental;
            }
        }
        relax[5] = pool.recent.iter().rev().take(6).any(|r| r.0 == t.orch);
        let deficits: [i32; 4] = std::array::from_fn(|i| {
            p.ranks[i] * (counts.iter().sum::<i32>() + 1) - counts[i] * 100
        });
        relax[6] = p.ranks[t.rank] == 0 || deficits.iter().any(|&v| v > deficits[t.rank]);
        relax[0] = !relax.iter().any(|&v| v);
        let reason = reasons
            .iter()
            .zip(relax)
            .filter_map(|(&s, b)| b.then_some(s))
            .collect::<Vec<_>>()
            .join(" · ");
        let source = if choice.saved {
            l.tr("Saved", "Préfaite", "Guardada")
        } else {
            l.tr("Generated", "Générée", "Generada")
        };
        let contrast = if t.traits[1] > t.traits[2] {
            l.tr("Rhythmic", "Rythmique", "Rítmico")
        } else if t.traits[2] > t.traits[1] {
            l.tr("Melodic", "Mélodique", "Melódico")
        } else {
            l.tr("Balanced profile", "Profil équilibré", "Perfil equilibrado")
        };
        let start = elapsed + gap;
        if pool.second_half.contains(&t.orch) {
            first_late.get_or_insert(start);
        }
        let actual_energy = mean_energy(choice.ids.iter().map(|id| pool.songs[id].traits[0]));
        report.push(format!(
            "{}:{:02} · {genre} · {} · {} · {source}\n{} · {contrast} · {} {}/5 → {}/5 · {reason}",
            start.as_secs() / 3600,
            start.as_secs() / 60 % 60,
            t.name,
            ["A", "B", "C", "D"][t.rank],
            ph.name,
            l.tr("Energy / target", "Énergie / cible", "Energía / objetivo"),
            actual_energy,
            energy
        ));
        counts[t.rank] += 1;
        pool.last = t.traits;
        pool.last[0] = actual_energy;
        pool.recent.push((t.orch, t.voice.clone(), t.year));
        for (i, id) in choice.ids.into_iter().enumerate() {
            let t = pool.songs.remove(&id).unwrap();
            if !t.title.is_empty() {
                titles.insert(t.title);
            }
            paths.insert(t.path.clone());
            items.push(Item {
                id,
                path: t.path,
                start: i == 0,
                eq: choice.eq,
                fingerprint: None,
            });
        }
        pool.songs
            .retain(|_, t| !paths.contains(&t.path) && !titles.contains(&t.title));
        elapsed += length;
        if elapsed >= target && (!p.finale || finish) {
            break;
        }
        pool.separator = true;
        regular = false;
        pool.next = (pool.next + 1) % 6;
        finish = p.finale && elapsed >= target && CYCLE[pool.next] == 0;
    }
    let seconds = elapsed.as_secs();
    report.insert(
        0,
        format!(
            "{}:{:02}:{:02} · A {} · B {} · C {} · D {}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60,
            counts[0],
            counts[1],
            counts[2],
            counts[3]
        ),
    );
    let openings = (!extension).then(|| {
        let opening = pool.recent.iter().take(OPENING_LEN).map(|r| r.0).collect();
        pool.openings.insert(0, opening);
        pool.openings.truncate(OPENING_HISTORY);
        std::mem::take(&mut pool.openings)
    });
    Ok((
        Output {
            items,
            report,
            openings,
        },
        elapsed,
        first_late,
    ))
}
