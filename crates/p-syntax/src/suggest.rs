//! Case-insensitive Damerau-Levenshtein typo suggestions for diagnostics.

/// Finds the closest candidate to `needle` using case-insensitive optimal string alignment
/// (Damerau-Levenshtein, treating adjacent character transpositions as distance 1) with a
/// length-proportional edit threshold.
pub fn did_you_mean<'a>(
    needle: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    if needle.is_empty() {
        return None;
    }
    let needle_chars: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    let max_dist = (needle_chars.len() / 3).clamp(1, 3);
    let mut best: Option<(&'a str, usize, bool)> = None;

    for cand in candidates {
        if cand == needle {
            continue;
        }
        let cand_chars: Vec<char> = cand.chars().flat_map(char::to_lowercase).collect();
        if needle_chars.len().abs_diff(cand_chars.len()) > max_dist {
            continue;
        }
        let dist = damerau_levenshtein(&needle_chars, &cand_chars);
        // `Q` is not like `S` at all.
        if dist <= max_dist && dist < needle_chars.len() {
            let exact_ci = dist == 0;
            let better = match best {
                None => true,
                Some((_, best_dist, best_ci)) => {
                    dist < best_dist || (dist == best_dist && exact_ci && !best_ci)
                }
            };
            if better {
                best = Some((cand, dist, exact_ci));
            }
        }
    }
    best.map(|(s, _, _)| s)
}

fn damerau_levenshtein(a: &[char], b: &[char]) -> usize {
    let m = a.len();
    let n = b.len();
    let mut dp = vec![vec![0usize; n + 1]; m + 1];
    for (i, row) in dp.iter_mut().enumerate().take(m + 1) {
        row[0] = i;
    }
    for (j, cell) in dp[0].iter_mut().enumerate().take(n + 1) {
        *cell = j;
    }
    for i in 1..=m {
        for j in 1..=n {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut val = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                val = val.min(dp[i - 2][j - 2] + 1);
            }
            dp[i][j] = val;
        }
    }
    dp[m][n]
}
