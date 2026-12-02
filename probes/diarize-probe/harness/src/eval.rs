//! Embedding pass, speaker-separation metrics and the Markdown report.

use crate::{audio, SpeakerEmbedder};
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Instant;

/// Thresholds swept by online clustering and re-identification.
pub const THRESHOLDS: [f32; 7] = [0.45, 0.50, 0.55, 0.60, 0.65, 0.70, 0.75];
/// Utterances per enrolled speaker kept as re-identification prototypes.
const PROTOTYPES: usize = 3;

#[derive(Deserialize)]
pub struct Manifest {
    pub name: String,
    #[serde(default)]
    pub same_gender_pairs: Vec<[String; 2]>,
    pub segments: Vec<Segment>,
}

#[derive(Deserialize)]
pub struct Segment {
    pub speaker: String,
    /// Relative to the manifest's directory, or absolute.
    pub file: PathBuf,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
}

/// One utterance: speaker index (order of first appearance) and 16 kHz mono PCM.
pub struct Clip {
    pub speaker: usize,
    pub pcm: Vec<f32>,
}

/// An L2-normalised embedding with its audio length and warm latency.
pub struct Embedded {
    pub speaker: usize,
    pub secs: f64,
    pub ms: f64,
    pub v: Vec<f32>,
}

/// Warms up on clip 0 (untimed), then times and L2-normalises one embedding per clip.
/// A NaN/Inf or zero-norm embedding fails the run.
pub fn embed_all(clips: &[Clip], e: &mut dyn SpeakerEmbedder) -> Result<Vec<Embedded>, String> {
    e.embed(&clips[0].pcm)?;
    clips
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let t = Instant::now();
            let mut v = e.embed(&c.pcm)?;
            let ms = t.elapsed().as_secs_f64() * 1e3;
            let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            if !norm.is_finite() || norm <= 1e-12 {
                return Err(format!(
                    "segment {i}: {} returned an embedding with L2 norm {norm}",
                    e.name()
                ));
            }
            v.iter_mut().for_each(|x| *x /= norm);
            let secs = c.pcm.len() as f64 / f64::from(audio::SAMPLE_RATE);
            Ok(Embedded {
                speaker: c.speaker,
                secs,
                ms,
                v,
            })
        })
        .collect()
}

/// Cosine similarity of two unit vectors.
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn unit(v: &[f32]) -> Vec<f32> {
    let norm = cosine(v, v).sqrt();
    v.iter().map(|x| x / norm).collect()
}

/// Same-speaker and different-speaker cosines over every pair.
fn pair_scores(es: &[&Embedded]) -> (Vec<f32>, Vec<f32>) {
    let (mut same, mut diff) = (Vec::new(), Vec::new());
    for (i, a) in es.iter().enumerate() {
        for b in &es[i + 1..] {
            let s = cosine(&a.v, &b.v);
            if a.speaker == b.speaker {
                same.push(s)
            } else {
                diff.push(s)
            }
        }
    }
    (same, diff)
}

/// Equal error rate (%) and its threshold, accepting a pair when its cosine >= threshold;
/// `None` without both same- and different-speaker pairs.
pub fn eer(same: &[f32], diff: &[f32]) -> Option<(f64, f32)> {
    if same.is_empty() || diff.is_empty() {
        return None;
    }
    let (mut s, mut d) = (same.to_vec(), diff.to_vec());
    s.sort_by(f32::total_cmp);
    d.sort_by(f32::total_cmp);
    s.iter()
        .chain(&d)
        .map(|&t| {
            let frr = s.partition_point(|&x| x < t) as f64 / s.len() as f64;
            let far = (d.len() - d.partition_point(|&x| x < t)) as f64 / d.len() as f64;
            (frr.max(far) * 100.0, t)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// Utterance indices in conversation order: each speaker's next utterance in turn.
pub fn round_robin(speakers: &[usize]) -> Vec<usize> {
    let mut per: Vec<Vec<usize>> = Vec::new();
    for (i, &s) in speakers.iter().enumerate() {
        if per.len() <= s {
            per.resize(s + 1, Vec::new());
        }
        per[s].push(i);
    }
    let longest = per.iter().map(Vec::len).max().unwrap_or(0);
    (0..longest)
        .flat_map(|k| per.iter().filter_map(move |p| p.get(k).copied()))
        .collect()
}

/// Online clustering: join the closest centroid (normalised running mean) when its cosine
/// >= `thr`, otherwise open a new cluster. Returns the cluster id of each input.
pub fn online_cluster(vs: &[&[f32]], thr: f32) -> Vec<usize> {
    let mut sums: Vec<Vec<f32>> = Vec::new();
    vs.iter()
        .map(|v| {
            let best = sums
                .iter()
                .map(|s| cosine(v, &unit(s)))
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(&b.1));
            match best {
                Some((c, score)) if score >= thr => {
                    sums[c].iter_mut().zip(*v).for_each(|(a, b)| *a += b);
                    c
                }
                _ => {
                    sums.push(v.to_vec());
                    sums.len() - 1
                }
            }
        })
        .collect()
}

/// Accuracy (%) under the best one-to-one cluster-to-speaker mapping (DP over speaker subsets).
pub fn mapped_accuracy(clusters: &[usize], speakers: &[usize]) -> f64 {
    let n_spk = speakers.iter().max().map_or(0, |m| m + 1);
    let n_cl = clusters.iter().max().map_or(0, |m| m + 1);
    let mut count = vec![vec![0usize; n_spk]; n_cl];
    for (&c, &s) in clusters.iter().zip(speakers) {
        count[c][s] += 1;
    }
    // dp[mask]: most utterances matched with the speakers in `mask` already taken.
    let mut dp = vec![0usize; 1 << n_spk];
    for row in &count {
        let prev = dp.clone();
        for (mask, &base) in prev.iter().enumerate() {
            for (s, &k) in row.iter().enumerate() {
                let bit = 1 << s;
                if mask & bit == 0 {
                    dp[mask | bit] = dp[mask | bit].max(base + k);
                }
            }
        }
    }
    dp.iter().max().copied().unwrap_or(0) as f64 * 100.0 / clusters.len() as f64
}

/// Clusters `embs` in round-robin order: (cluster count, mapped accuracy %).
pub fn cluster_eval(embs: &[Embedded], thr: f32) -> (usize, f64) {
    let order = round_robin(&embs.iter().map(|x| x.speaker).collect::<Vec<_>>());
    let vs: Vec<&[f32]> = order.iter().map(|&i| embs[i].v.as_slice()).collect();
    let labels: Vec<usize> = order.iter().map(|&i| embs[i].speaker).collect();
    let ids = online_cluster(&vs, thr);
    (
        ids.iter().max().map_or(0, |m| m + 1),
        mapped_accuracy(&ids, &labels),
    )
}

/// Multi-prototype re-identification. With 4+ speakers the last one is an unenrolled stranger;
/// every other speaker enrolls its first 3 utterances. Returns, for the remaining enrolled
/// utterances, (best match is the right speaker, best max-prototype cosine), and the stranger's
/// best cosines.
pub fn reid_scores(embs: &[Embedded], n_spk: usize) -> (Vec<(bool, f32)>, Vec<f32>) {
    let stranger = (n_spk >= 4).then_some(n_spk - 1);
    let mut protos: Vec<Vec<&[f32]>> = vec![Vec::new(); n_spk];
    let mut probes = Vec::new();
    for e in embs {
        if Some(e.speaker) != stranger && protos[e.speaker].len() < PROTOTYPES {
            protos[e.speaker].push(&e.v);
        } else {
            probes.push(e);
        }
    }
    let (mut enrolled, mut strangers) = (Vec::new(), Vec::new());
    for e in probes {
        let (spk, score) = protos
            .iter()
            .enumerate()
            .flat_map(|(s, ps)| ps.iter().map(move |p| (s, cosine(&e.v, p))))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .expect("the first utterance is always enrolled");
        if Some(e.speaker) == stranger {
            strangers.push(score);
        } else {
            enrolled.push((spk == e.speaker, score));
        }
    }
    (enrolled, strangers)
}

/// (enrolled top-1 %, stranger FAR %) at `thr`: an enrolled utterance counts when its best match
/// is right and reaches `thr`; a stranger utterance is a false accept when any match reaches `thr`.
pub fn reid_rates(
    enrolled: &[(bool, f32)],
    strangers: &[f32],
    thr: f32,
) -> (Option<f64>, Option<f64>) {
    let rate = |hits: usize, n: usize| (n > 0).then(|| hits as f64 * 100.0 / n as f64);
    let top1 = enrolled.iter().filter(|(ok, s)| *ok && *s >= thr).count();
    let far = strangers.iter().filter(|&&s| s >= thr).count();
    (rate(top1, enrolled.len()), rate(far, strangers.len()))
}

fn mean(x: &[f32]) -> f32 {
    x.iter().sum::<f32>() / x.len() as f32
}

fn spread(x: &[f32]) -> String {
    if x.is_empty() {
        return "-".into();
    }
    let min = x.iter().copied().fold(f32::INFINITY, f32::min);
    let max = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    format!("{:.3} / {min:.3} / {max:.3}", mean(x))
}

fn eer_cell(same: &[f32], diff: &[f32]) -> String {
    eer(same, diff).map_or("-".into(), |(p, _)| format!("{p:.1}"))
}

fn opt(x: Option<f64>) -> String {
    x.map_or("-".into(), |p| format!("{p:.1}"))
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

/// Embeds `clips` and prints the Summary, Duration Buckets, Cosine Separation, Online
/// Clustering and Re-ID sections, plus the raw/padded/padded+trim comparison with `pad_ms`.
pub fn report(
    m: &Manifest,
    names: &[String],
    clips: &[Clip],
    load_ms: f64,
    pad_ms: Option<u64>,
    e: &mut dyn SpeakerEmbedder,
) -> Result<(), String> {
    let embs = embed_all(clips, e)?;
    println!("# Diarize probe: {}\n", m.name);
    println!("## Summary\n\n| backend | dim | load_ms | segments | speakers |\n|---|---:|---:|---:|---:|");
    let (backend, dim, segments, speakers) = (e.name(), e.dim(), embs.len(), names.len());
    println!("| {backend} | {dim} | {load_ms:.1} | {segments} | {speakers} |");

    println!(
        "\n## Duration Buckets\n\n| bucket | count | warm p50 / p95 / max (ms) | RTF | EER(%) |"
    );
    println!("|---|---:|---|---:|---:|");
    let buckets = [
        ("short <1.8s", 0.0, 1.8),
        ("medium 1.8-3.5s", 1.8, 3.5),
        ("long >=3.5s", 3.5, f64::INFINITY),
        ("all", 0.0, f64::INFINITY),
    ];
    for (label, lo, hi) in buckets {
        let es: Vec<&Embedded> = embs.iter().filter(|x| (lo..hi).contains(&x.secs)).collect();
        if es.is_empty() {
            println!("| {label} | 0 | - | - | - |");
            continue;
        }
        let mut ms: Vec<f64> = es.iter().map(|x| x.ms).collect();
        ms.sort_by(f64::total_cmp);
        let rtf = ms.iter().sum::<f64>() / 1e3 / es.iter().map(|x| x.secs).sum::<f64>();
        let (same, diff) = pair_scores(&es);
        let (p50, p95, max) = (pct(&ms, 0.50), pct(&ms, 0.95), ms[ms.len() - 1]);
        let eer = eer_cell(&same, &diff);
        println!(
            "| {label} | {} | {p50:.1} / {p95:.1} / {max:.1} | {rtf:.3} | {eer} |",
            es.len()
        );
    }

    let all: Vec<&Embedded> = embs.iter().collect();
    let (same, diff) = pair_scores(&all);
    println!("\n## Cosine Separation\n\n| pairs | count | mean / min / max |\n|---|---:|---|");
    println!("| same-speaker | {} | {} |", same.len(), spread(&same));
    println!("| diff-speaker | {} | {} |", diff.len(), spread(&diff));
    let margin = match same.is_empty() || diff.is_empty() {
        true => "-".into(),
        false => format!("{:.3}", mean(&same) - mean(&diff)),
    };
    let overall =
        eer(&same, &diff).map_or("-".into(), |(p, t)| format!("{p:.1}% at threshold {t:.3}"));
    println!("\nmargin (same mean - diff mean): {margin}; EER: {overall}");
    if !m.same_gender_pairs.is_empty() {
        println!("\n| same-gender pair | diff mean / min / max |\n|---|---|");
        for [a, b] in &m.same_gender_pairs {
            let idx = |n: &String| names.iter().position(|x| x == n);
            let side = |i| embs.iter().filter(move |x| Some(x.speaker) == i);
            let scores: Vec<f32> = side(idx(a))
                .flat_map(|x| side(idx(b)).map(|y| cosine(&x.v, &y.v)))
                .collect();
            println!("| {a} vs {b} | {} |", spread(&scores));
        }
    }

    println!(
        "\n## Online Cosine Clustering (round-robin order)\n\n| threshold | clusters | accuracy% |"
    );
    println!("|---:|---:|---:|");
    for thr in THRESHOLDS {
        let (clusters, acc) = cluster_eval(&embs, thr);
        println!("| {thr:.2} | {clusters} | {acc:.1} |");
    }

    let (enrolled, strangers) = reid_scores(&embs, names.len());
    let stranger = match names.len() >= 4 {
        true => names[names.len() - 1].as_str(),
        false => "none (fewer than 4 speakers)",
    };
    println!("\n## Cross-Session Multi-Prototype Re-ID + Stranger FAR\n");
    println!(
        "Enrolled: first {PROTOTYPES} utterances of each other speaker. Stranger: {stranger}.\n"
    );
    println!("| threshold | enrolled_top1% | stranger_far% |\n|---:|---:|---:|");
    for thr in THRESHOLDS {
        let (top1, far) = reid_rates(&enrolled, &strangers, thr);
        println!("| {thr:.2} | {} | {} |", opt(top1), opt(far));
    }

    if let Some(pad) = pad_ms {
        let pass = |f: &dyn Fn(&[f32]) -> Vec<f32>| -> Vec<Clip> {
            clips
                .iter()
                .map(|c| Clip {
                    speaker: c.speaker,
                    pcm: f(&c.pcm),
                })
                .collect()
        };
        let padded = embed_all(&pass(&|p| audio::pad_silence(p, pad)), e)?;
        let trimmed = embed_all(
            &pass(&|p| audio::trim_silence(&audio::pad_silence(p, pad))),
            e,
        )?;
        println!(
            "\n## Padding (--pad-ms {pad})\n\n| pass | EER(%) | best online acc% (threshold) |"
        );
        println!("|---|---:|---:|");
        for (label, run) in [
            ("raw", &embs),
            ("padded", &padded),
            ("padded+trim", &trimmed),
        ] {
            let all: Vec<&Embedded> = run.iter().collect();
            let (same, diff) = pair_scores(&all);
            let (thr, (_, acc)) = THRESHOLDS
                .iter()
                .map(|&t| (t, cluster_eval(run, t)))
                .max_by(|a, b| a.1 .1.total_cmp(&b.1 .1))
                .expect("THRESHOLDS is not empty");
            println!(
                "| {label} | {} | {acc:.1} ({thr:.2}) |",
                eer_cell(&same, &diff)
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emb(speaker: usize, v: &[f32]) -> Embedded {
        Embedded {
            speaker,
            secs: 1.0,
            ms: 1.0,
            v: unit(v),
        }
    }

    /// Deterministic fake that returns the same vector for every clip.
    struct Fixed(Vec<f32>);

    impl SpeakerEmbedder for Fixed {
        fn name(&self) -> &'static str {
            "fixed"
        }

        fn dim(&self) -> usize {
            self.0.len()
        }

        fn embed(&mut self, _: &[f32]) -> Result<Vec<f32>, String> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn nan_and_zero_embeddings_fail_and_valid_ones_are_normalised() {
        let clips = [Clip {
            speaker: 0,
            pcm: vec![0.1; 16_000],
        }];
        let nan = embed_all(&clips, &mut Fixed(vec![f32::NAN, 1.0]))
            .err()
            .unwrap();
        let zero = embed_all(&clips, &mut Fixed(vec![0.0, 0.0])).err().unwrap();
        assert!(nan.starts_with("segment 0: fixed"), "{nan}");
        assert!(zero.starts_with("segment 0: fixed"), "{zero}");
        let ok = embed_all(&clips, &mut Fixed(vec![3.0, 4.0])).unwrap();
        assert_eq!(ok[0].v, vec![0.6, 0.8]);
        assert_eq!(ok[0].secs, 1.0);
    }

    #[test]
    fn cosine_and_eer() {
        let diagonal = cosine(&unit(&[1.0, 0.0]), &unit(&[1.0, 1.0]));
        assert!((diagonal - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert_eq!(cosine(&unit(&[2.0, 0.0]), &unit(&[0.0, 5.0])), 0.0);
        assert_eq!(eer(&[0.9, 0.8, 0.7], &[0.1, 0.2, 0.3]), Some((0.0, 0.7)));
        let (overlap, _) = eer(&[0.9, 0.4], &[0.5, 0.1]).unwrap();
        assert_eq!(overlap, 50.0);
        assert_eq!(eer(&[0.9], &[]), None);
    }

    #[test]
    fn online_clustering_runs_round_robin_with_best_mapping() {
        assert_eq!(round_robin(&[0, 0, 0, 1, 1, 2]), vec![0, 3, 5, 1, 4, 2]);
        // Two speakers near orthogonal axes, listed speaker by speaker; within-speaker cosine 0.98.
        let embs = vec![
            emb(0, &[1.0, 0.1]),
            emb(0, &[1.0, -0.1]),
            emb(1, &[0.1, 1.0]),
            emb(1, &[-0.1, 1.0]),
        ];
        assert_eq!(cluster_eval(&embs, 0.5), (2, 100.0));
        assert_eq!(cluster_eval(&embs, 0.999), (4, 50.0));
        assert_eq!(cluster_eval(&embs, -1.0), (1, 50.0));
        assert_eq!(mapped_accuracy(&[0, 0, 1, 2], &[0, 0, 1, 1]), 75.0);
        assert_eq!(mapped_accuracy(&[0, 1, 1, 1], &[0, 0, 1, 1]), 75.0);
    }

    #[test]
    fn reid_keeps_three_prototypes_and_measures_stranger_far() {
        // Speakers 0..2 on their own axes, 4 utterances each; speaker 3 is the stranger.
        let mut embs = Vec::new();
        for s in 0..3 {
            let mut v = [0.0f32; 4];
            v[s] = 1.0;
            v[3] = 0.1 * s as f32; // distinct prototypes, same direction
            for u in 0..4 {
                let mut w = v;
                w[(s + 1) % 3] = 0.05 * u as f32;
                embs.push(emb(s, &w));
            }
        }
        embs.push(emb(3, &[0.8, 0.0, 0.0, 0.6]));
        embs.push(emb(3, &[0.0, 0.0, 0.0, 1.0]));

        let (enrolled, strangers) = reid_scores(&embs, 4);
        assert_eq!(enrolled.len(), 3);
        assert!(enrolled.iter().all(|&(ok, s)| ok && s > 0.99));
        assert_eq!(strangers.len(), 2);
        assert_eq!(
            reid_rates(&enrolled, &strangers, 0.75),
            (Some(100.0), Some(50.0))
        );
        assert_eq!(
            reid_rates(&enrolled, &strangers, 0.85),
            (Some(100.0), Some(0.0))
        );

        // Three speakers: nobody is a stranger; the 4th utterance of each is re-identified.
        let (enrolled, strangers) = reid_scores(&embs[..12], 3);
        assert_eq!((enrolled.len(), strangers.len()), (3, 0));
        assert_eq!(reid_rates(&enrolled, &strangers, 0.75), (Some(100.0), None));
    }
}
