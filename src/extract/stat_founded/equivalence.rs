//! The equivalence test of one class for each row type (method, Definitions "Rows, Test Pairs,
//! Baseline Pairs and Strata" and "Equivalence Test").

use std::collections::{BTreeSet, HashMap};

use process_mining::core::event_data::object_centric::linked_ocel::slim_linked_ocel::{
    ObjectIndex, SlimLinkedOCEL,
};

use super::{
    Config,
    classes::{Neighborhood, ix},
    student_t::student_t_cdf,
    traces::Distances,
};

/// The result of testing a class `c` for one row type `τ` with test pairs
#[derive(Debug, Clone, PartialEq)]
pub struct TestResult {
    /// Position of `c` in [`StatFounded::classes`](super::StatFounded::classes)
    pub class: usize,
    /// The row type `τ`, an index into the log's `get_ob_types()`
    pub row_type: usize,
    /// `|X|`: the rows
    pub n_rows: usize,
    /// `|P|`: the test pairs (estimated from a sample in large neighborhoods)
    pub n_test_pairs: f64,
    /// `|P*|`: the test pairs whose strata have baseline pairs (estimated likewise)
    pub n_used_pairs: f64,
    /// The baseline pairs used, sampled per pair of strata if there are many
    pub n_baseline_pairs: usize,
    /// `g`: the objects through which the pairs in `P*` are linked
    pub n_groups: usize,
    /// `T`: mean distance of the test pairs in `P*`
    pub t: f64,
    /// `T_0`: mean baseline distance of their strata
    pub t0: f64,
    /// The effect `ρ̂ = 1 - T / T_0`
    pub rho: f64,
    /// Mean neighborhood size as seen by a row, `Σ m_o² / Σ m_o`
    pub m_bar: f64,
    /// The margin `δ`
    pub delta: f64,
    /// Jackknife standard error of `ρ̂`; NaN if not testable
    pub se: f64,
    /// `p_(c, τ)`; 1 if not testable
    pub p_value: f64,
    /// Whether `P*` is non-empty, `g >= min_groups` and every jackknife replicate is defined
    pub testable: bool,
    /// Whether every object of `c` that links two objects of type `τ` links every object of `τ`
    /// that can be a row. Each of them adds the same dependence to every pair of rows, which
    /// cancels out of comparisons between them, so `τ` abstains from the decision about `c` and
    /// is not tested. (Universal objects beside others are left out of the test of `τ`, which
    /// then covers the others only.)
    pub implied: bool,
}

/// What the test of every class needs about the log
pub(crate) struct Context<'a> {
    pub locel: &'a SlimLinkedOCEL,
    pub cfg: &'a Config,
    /// `u_L(x)` for every object, sorted
    pub units_of: &'a [Vec<u32>],
    /// For every object, the (class, center) of every neighborhood of a tested class that
    /// contains it, sorted, without the neighborhoods universal for its type. Two objects are
    /// linked via a tested class iff their lists intersect.
    pub links: &'a [Vec<(u32, u32)>],
    /// Whether each object can be a row: it has a unit (with
    /// [`Config::single_unit_rows`], exactly one)
    pub is_row: &'a [bool],
    /// For every object type, its objects that can be rows
    pub n_rows: &'a [usize],
    /// Per class, the (neighborhood, type `τ`) where the neighborhood holds every object of `τ`
    /// that can be a row
    pub universal: &'a [Vec<(usize, usize)>],
    /// `implied[c][τ]`: see [`TestResult::implied`]
    pub implied: &'a [Vec<bool>],
}

impl Context<'_> {
    /// The centers of the neighborhoods of `class` that contain `x`, sorted; `deg_c(x)` is their
    /// number
    fn centers(&self, x: ObjectIndex, class: u32) -> &[(u32, u32)] {
        let links = &self.links[ix(x)];
        let start = links.partition_point(|&(c, _)| c < class);
        let end = links.partition_point(|&(c, _)| c <= class);
        &links[start..end]
    }

    fn share_unit(&self, x: ObjectIndex, y: ObjectIndex) -> bool {
        intersect(&self.units_of[ix(x)], &self.units_of[ix(y)])
    }

    fn linked_via_tested(&self, x: ObjectIndex, y: ObjectIndex) -> bool {
        intersect(&self.links[ix(x)], &self.links[ix(y)])
    }
}

fn intersect<T: Ord>(a: &[T], b: &[T]) -> bool {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => return true,
        }
    }
    false
}

/// SplitMix64, so that sampling is reproducible without a dependency
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        let mut rng = Rng(seed);
        rng.next();
        rng
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// Two distinct positions below `n >= 2`
    fn distinct_pair(&mut self, n: usize) -> (usize, usize) {
        let i = self.below(n);
        let j = self.below(n - 1);
        (i, if j >= i { j + 1 } else { j })
    }
}

/// The pairs `(i, j)`, `i < j`, of `n` items, or `max` sampled ones with the weight that makes
/// sums over them estimate sums over all pairs
fn pairs(n: usize, max: usize, rng: &mut Rng) -> (Vec<(usize, usize)>, f64) {
    let total = n * n.saturating_sub(1) / 2;
    if total <= max {
        let all = (0..n)
            .flat_map(|i| (i + 1..n).map(move |j| (i, j)))
            .collect();
        (all, 1.0)
    } else {
        let sample = (0..max).map(|_| rng.distinct_pair(n)).collect();
        (sample, total as f64 / max as f64)
    }
}

/// A pair with its distance and the pair of strata of its rows
struct Pair {
    x: ObjectIndex,
    y: ObjectIndex,
    weight: f64,
    d: f64,
    cell: usize,
}

/// Per pair of strata: weighted count and distance sum of test pairs and of baseline pairs
#[derive(Clone)]
struct Sums {
    test_n: Vec<f64>,
    test_d: Vec<f64>,
    base_n: Vec<f64>,
    base_d: Vec<f64>,
}

impl Sums {
    fn new(cells: usize) -> Self {
        Sums {
            test_n: vec![0.0; cells],
            test_d: vec![0.0; cells],
            base_n: vec![0.0; cells],
            base_d: vec![0.0; cells],
        }
    }

    /// `(|P*|, T, T_0)`, or `None` if `P*` is empty
    fn means(&self) -> Option<(f64, f64, f64)> {
        let (mut n, mut sum_d, mut sum_d0) = (0.0, 0.0, 0.0);
        for cell in 0..self.test_n.len() {
            if self.test_n[cell] > 0.0 && self.base_n[cell] > 0.0 {
                n += self.test_n[cell];
                sum_d += self.test_d[cell];
                sum_d0 += self.test_n[cell] * self.base_d[cell] / self.base_n[cell];
            }
        }
        (n > 0.0).then(|| (n, sum_d / n, sum_d0 / n))
    }
}

fn is_row(ctx: &Context, x: ObjectIndex) -> bool {
    ctx.is_row[ix(x)]
}

/// The row types of a class with neighborhoods `nbs`: the types of its members with a unit,
/// ascending
pub(crate) fn row_types(ctx: &Context, nbs: &[Neighborhood]) -> Vec<usize> {
    let row_types: BTreeSet<usize> = nbs
        .iter()
        .flat_map(|nb| &nb.members)
        .filter(|&&x| is_row(ctx, x))
        .map(|x| x.get_ob(ctx.locel).object_type)
        .collect();
    row_types.into_iter().collect()
}

/// Test `class` (with neighborhoods `nbs`) for `row_type`; `None` if there are no test pairs.
/// An implied row type is not tested.
pub(crate) fn test_class(
    ctx: &Context,
    dist: &mut Distances,
    class: usize,
    row_type: usize,
    nbs: &[Neighborhood],
) -> Option<TestResult> {
    if ctx.implied[class][row_type] {
        let n = ctx.n_rows[row_type];
        return Some(TestResult {
            class,
            row_type,
            n_rows: n,
            n_test_pairs: (n * (n - 1) / 2) as f64,
            n_used_pairs: 0.0,
            n_baseline_pairs: 0,
            n_groups: 0,
            t: f64::NAN,
            t0: f64::NAN,
            rho: f64::NAN,
            m_bar: f64::NAN,
            delta: f64::NAN,
            se: f64::NAN,
            p_value: 1.0,
            testable: false,
            implied: true,
        });
    }
    // Universal neighborhoods link no rows, as in `links`
    let rows: Vec<Vec<ObjectIndex>> = nbs
        .iter()
        .enumerate()
        .map(|(k, nb)| {
            if ctx.universal[class].contains(&(k, row_type)) {
                return Vec::new();
            }
            nb.members
                .iter()
                .copied()
                .filter(|&x| is_row(ctx, x) && x.get_ob(ctx.locel).object_type == row_type)
                .collect()
        })
        .collect();
    test_row_type(ctx, dist, class, row_type, nbs, &rows)
}

/// Test `class` for `row_type`; `rows[k]` are the rows in `nbs[k]`. `None` if there are no test
/// pairs.
fn test_row_type(
    ctx: &Context,
    dist: &mut Distances,
    class: usize,
    row_type: usize,
    nbs: &[Neighborhood],
    rows: &[Vec<ObjectIndex>],
) -> Option<TestResult> {
    let cfg = ctx.cfg;
    let c = class as u32;
    let mut rng = Rng::new(cfg.seed ^ ((class as u64) << 32 | row_type as u64));

    // Strata `(⌊log2 deg⌋, min(|u|, 2))`, and cells: unordered pairs of strata
    let mut strata: HashMap<(u32, usize), usize> = HashMap::new();
    let mut stratum_of: HashMap<ObjectIndex, usize> = HashMap::new();
    let mut rows_of_stratum: Vec<Vec<ObjectIndex>> = Vec::new();
    for &x in rows.iter().flatten() {
        if stratum_of.contains_key(&x) {
            continue;
        }
        let key = (
            (ctx.centers(x, c).len() as u32).ilog2(),
            ctx.units_of[ix(x)].len().min(2),
        );
        let next = strata.len();
        let s = *strata.entry(key).or_insert(next);
        if s == rows_of_stratum.len() {
            rows_of_stratum.push(Vec::new());
        }
        rows_of_stratum[s].push(x);
        stratum_of.insert(x, s);
    }
    let n_strata = rows_of_stratum.len();
    let cell = |s: usize, t: usize| {
        let (s, t) = (s.min(t), s.max(t));
        s * n_strata + t
    };

    // Test pairs: linked rows without a common unit. A pair linked through several objects is
    // kept only in the neighborhood of the first one.
    let mut test_pairs: Vec<Pair> = Vec::new();
    let mut cells_of_nb: Vec<Vec<usize>> = vec![Vec::new(); nbs.len()];
    let mut n_test_pairs = 0.0;
    for (k, nb) in nbs.iter().enumerate() {
        let rows = &rows[k];
        let (sample, weight) = pairs(rows.len(), cfg.max_pairs_per_neighborhood, &mut rng);
        for (i, j) in sample {
            let (x, y) = (rows[i], rows[j]);
            if ctx.share_unit(x, y) {
                continue;
            }
            let pair_cell = cell(stratum_of[&x], stratum_of[&y]);
            cells_of_nb[k].push(pair_cell);
            let first = ctx
                .centers(x, c)
                .iter()
                .find(|link| ctx.centers(y, c).binary_search(link).is_ok());
            if first.map(|&(_, center)| center) != Some(nb.center.into_inner()) {
                continue;
            }
            n_test_pairs += weight;
            test_pairs.push(Pair {
                x,
                y,
                weight,
                d: dist.distance(x, y),
                cell: pair_cell,
            });
        }
        cells_of_nb[k].sort_unstable();
        cells_of_nb[k].dedup();
    }
    if test_pairs.is_empty() {
        return None;
    }

    // Baseline pairs: rows without a common unit, not linked via any tested class, only for the
    // cells that test pairs need
    let needed: BTreeSet<usize> = test_pairs.iter().map(|p| p.cell).collect();
    let mut base_pairs: Vec<Pair> = Vec::new();
    for s in 0..n_strata {
        for t in s..n_strata {
            let pair_cell = cell(s, t);
            if !needed.contains(&pair_cell) {
                continue;
            }
            let (a, b) = (&rows_of_stratum[s], &rows_of_stratum[t]);
            let candidates: Vec<(ObjectIndex, ObjectIndex)> = if s == t {
                let (sample, _) = pairs(a.len(), cfg.max_baseline_pairs_per_cell, &mut rng);
                sample.into_iter().map(|(i, j)| (a[i], a[j])).collect()
            } else if a.len() * b.len() <= cfg.max_baseline_pairs_per_cell {
                a.iter()
                    .flat_map(|&x| b.iter().map(move |&y| (x, y)))
                    .collect()
            } else {
                (0..cfg.max_baseline_pairs_per_cell)
                    .map(|_| (a[rng.below(a.len())], b[rng.below(b.len())]))
                    .collect()
            };
            for (x, y) in candidates {
                if ctx.share_unit(x, y) || ctx.linked_via_tested(x, y) {
                    continue;
                }
                base_pairs.push(Pair {
                    x,
                    y,
                    weight: 1.0,
                    d: dist.distance(x, y),
                    cell: pair_cell,
                });
            }
        }
    }

    let mut full = Sums::new(n_strata * n_strata);
    for p in &test_pairs {
        full.test_n[p.cell] += p.weight;
        full.test_d[p.cell] += p.weight * p.d;
    }
    for p in &base_pairs {
        full.base_n[p.cell] += 1.0;
        full.base_d[p.cell] += p.d;
    }

    // Margin from the neighborhood sizes as seen by a row
    let (sum_m, sum_m2) = rows.iter().fold((0.0, 0.0), |(s, s2), r| {
        let m = r.len() as f64;
        (s + m, s2 + m * m)
    });
    let m_bar = sum_m2 / sum_m;
    let delta = cfg.delta.unwrap_or((cfg.kappa - 1.0) / (m_bar - 1.0));

    let mut result = TestResult {
        class,
        row_type,
        n_rows: stratum_of.len(),
        n_test_pairs,
        n_used_pairs: 0.0,
        n_baseline_pairs: base_pairs.len(),
        n_groups: 0,
        t: f64::NAN,
        t0: f64::NAN,
        rho: f64::NAN,
        m_bar,
        delta,
        se: f64::NAN,
        p_value: 1.0,
        testable: false,
        implied: false,
    };
    let Some((n_used, t, t0)) = full.means() else {
        return Some(result);
    };
    let rho = 1.0 - t / t0;
    result.n_used_pairs = n_used;
    result.t = t;
    result.t0 = t0;
    result.rho = rho;
    // The objects through which pairs in P* are linked
    let groups: Vec<usize> = (0..nbs.len())
        .filter(|&k| cells_of_nb[k].iter().any(|&cell| full.base_n[cell] > 0.0))
        .collect();
    let g = groups.len();
    result.n_groups = g;
    // T_0 = 0: all baseline traces are equal, so there is no scale to compare with
    if g < cfg.min_groups || t0 == 0.0 {
        return Some(result);
    }

    // Jackknife: replicate k leaves out the rows of the k-th neighborhood, from test and
    // baseline pairs alike
    let replicate_of: HashMap<u32, usize> = groups
        .iter()
        .enumerate()
        .map(|(r, &k)| (nbs[k].center.into_inner(), r))
        .collect();
    let mut left_out: Vec<Sums> = vec![Sums::new(n_strata * n_strata); g];
    let mut touched = Vec::new();
    for (pairs, is_test) in [(&test_pairs, true), (&base_pairs, false)] {
        for p in pairs {
            touched.clear();
            touched.extend(
                ctx.centers(p.x, c)
                    .iter()
                    .chain(ctx.centers(p.y, c))
                    .filter_map(|(_, center)| replicate_of.get(center).copied()),
            );
            touched.sort_unstable();
            touched.dedup();
            for &r in &touched {
                let sums = &mut left_out[r];
                if is_test {
                    sums.test_n[p.cell] += p.weight;
                    sums.test_d[p.cell] += p.weight * p.d;
                } else {
                    sums.base_n[p.cell] += 1.0;
                    sums.base_d[p.cell] += p.d;
                }
            }
        }
    }
    let mut replicates = Vec::with_capacity(g);
    for out in &left_out {
        let mut rest = full.clone();
        for cell in 0..rest.test_n.len() {
            rest.test_n[cell] -= out.test_n[cell];
            rest.test_d[cell] -= out.test_d[cell];
            rest.base_n[cell] -= out.base_n[cell];
            rest.base_d[cell] -= out.base_d[cell];
        }
        // Rounding can leave tiny positive counts behind
        for n in rest.test_n.iter_mut().chain(&mut rest.base_n) {
            if *n < 1e-9 {
                *n = 0.0;
            }
        }
        match rest.means() {
            Some((_, t, t0)) if t0 > 0.0 => replicates.push(1.0 - t / t0),
            _ => return Some(result),
        }
    }
    let gf = g as f64;
    let mean = replicates.iter().sum::<f64>() / gf;
    let se = ((gf - 1.0) / gf * replicates.iter().map(|r| (r - mean).powi(2)).sum::<f64>()).sqrt();
    result.se = se;
    result.testable = true;
    result.p_value = if se > 0.0 {
        student_t_cdf((rho - delta) / se, gf - 1.0)
    } else if rho < delta {
        0.0
    } else {
        1.0
    };
    Some(result)
}
