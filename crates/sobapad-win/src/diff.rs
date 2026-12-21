//! 行単位の差分(Myers 法)と、表示用の行(前後の文脈だけを残して、同じ部分は畳む)。現行の diff.ts と同じ考え方。

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Eq,
    Add,
    Del,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Op {
    pub kind: Kind,
    pub text: String,
}

/// 編集距離の上限。これを超える差分は計算を諦める(巨大な差分で固まらないように)
pub const MAX_EDIT_DISTANCE: usize = 3000;

/// `a` から `b` への行の差分。編集距離が `max_d` を超えれば None。
pub fn diff_lines(a: &[String], b: &[String], max_d: usize) -> Option<Vec<Op>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let max = (n + m).min(max_d as isize);
    // trace[d][k + d + 1] = ラウンド d の開始時点の v[k](k は -d-1 ..= d+1)
    let mut trace: Vec<Vec<i32>> = Vec::new();
    let mut v = vec![0i32; (2 * max + 3) as usize];
    let at = |k: isize| (k + max + 1) as usize;
    let mut found: Option<isize> = None;
    'outer: for d in 0..=max {
        trace.push(((-d - 1)..=(d + 1)).map(|k| v[at(k)]).collect());
        let mut k = -d;
        while k <= d {
            let mut x = if k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]) {
                v[at(k + 1)]
            } else {
                v[at(k - 1)] + 1
            } as isize;
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[at(k)] = x as i32;
            if x >= n && y >= m {
                found = Some(d);
                break 'outer;
            }
            k += 2;
        }
    }
    let d_end = found?;
    // 後ろからたどって編集列を復元する
    let (mut x, mut y) = (n, m);
    let mut rev: Vec<Op> = Vec::new();
    for d in (0..=d_end).rev() {
        let vd = &trace[d as usize];
        let get = |k: isize| vd[(k + d + 1) as usize] as isize;
        let k = x - y;
        let prev_k = if k == -d || (k != d && get(k - 1) < get(k + 1)) {
            k + 1
        } else {
            k - 1
        };
        let (px, py) = (get(prev_k), get(prev_k) - prev_k);
        while x > px && y > py {
            rev.push(Op {
                kind: Kind::Eq,
                text: a[(x - 1) as usize].clone(),
            });
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            if x == px {
                rev.push(Op {
                    kind: Kind::Add,
                    text: b[(y - 1) as usize].clone(),
                });
            } else {
                rev.push(Op {
                    kind: Kind::Del,
                    text: a[(x - 1) as usize].clone(),
                });
            }
        }
        x = px;
        y = py;
    }
    rev.reverse();
    Some(rev)
}

/// 画面に出す 1 行
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Row {
    pub kind: Kind,
    pub old_no: Option<usize>,
    pub new_no: Option<usize>,
    pub text: String,
    /// 畳んだ「同じ部分」の行数(0 でなければ「… N 行は同じ …」の行)
    pub skipped: usize,
}

/// 差分から表示行を作る。変更の前後 `context` 行だけを残し、離れた同じ部分は 1 行に畳む。
pub fn to_rows(ops: &[Op], context: usize) -> Vec<Row> {
    let (mut old_no, mut new_no) = (0usize, 0usize);
    let numbered: Vec<(Kind, Option<usize>, Option<usize>, &str)> = ops
        .iter()
        .map(|o| match o.kind {
            Kind::Eq => {
                old_no += 1;
                new_no += 1;
                (o.kind, Some(old_no), Some(new_no), o.text.as_str())
            }
            Kind::Add => {
                new_no += 1;
                (o.kind, None, Some(new_no), o.text.as_str())
            }
            Kind::Del => {
                old_no += 1;
                (o.kind, Some(old_no), None, o.text.as_str())
            }
        })
        .collect();
    let changed: Vec<usize> = numbered
        .iter()
        .enumerate()
        .filter(|(_, r)| r.0 != Kind::Eq)
        .map(|(i, _)| i)
        .collect();
    let mut keep = vec![false; numbered.len()];
    for &i in &changed {
        for slot in keep
            .iter_mut()
            .take((i + context + 1).min(numbered.len()))
            .skip(i.saturating_sub(context))
        {
            *slot = true;
        }
    }
    let mut out = Vec::new();
    let mut skipped = 0;
    for (i, r) in numbered.iter().enumerate() {
        if keep[i] {
            if skipped > 0 {
                out.push(Row {
                    kind: Kind::Eq,
                    old_no: None,
                    new_no: None,
                    text: String::new(),
                    skipped,
                });
                skipped = 0;
            }
            out.push(Row {
                kind: r.0,
                old_no: r.1,
                new_no: r.2,
                text: r.3.to_string(),
                skipped: 0,
            });
        } else {
            skipped += 1;
        }
    }
    if skipped > 0 {
        out.push(Row {
            kind: Kind::Eq,
            old_no: None,
            new_no: None,
            text: String::new(),
            skipped,
        });
    }
    out
}

/// (追加行数, 削除行数)
pub fn count_changes(ops: &[Op]) -> (usize, usize) {
    (
        ops.iter().filter(|o| o.kind == Kind::Add).count(),
        ops.iter().filter(|o| o.kind == Kind::Del).count(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(str::to_string).collect()
    }

    fn kinds(ops: &[Op]) -> String {
        ops.iter()
            .map(|o| match o.kind {
                Kind::Eq => '=',
                Kind::Add => '+',
                Kind::Del => '-',
            })
            .collect()
    }

    #[test]
    fn finds_the_shortest_edit_script() {
        let ops = diff_lines(
            &lines("a\nb\nc\nd"),
            &lines("a\nx\nc\nd\ne"),
            MAX_EDIT_DISTANCE,
        )
        .unwrap();
        assert_eq!(count_changes(&ops), (2, 1)); // b→x(削除 1・追加 1)と、e の追加
        assert_eq!(
            ops.iter()
                .filter(|o| o.kind != Kind::Add)
                .map(|o| o.text.as_str())
                .collect::<Vec<_>>(),
            ["a", "b", "c", "d"]
        );
        assert!(kinds(&ops).starts_with('='));
        // 結果を元に戻すと b になる
        let rebuilt: Vec<&str> = ops
            .iter()
            .filter(|o| o.kind != Kind::Del)
            .map(|o| o.text.as_str())
            .collect();
        assert_eq!(rebuilt, ["a", "x", "c", "d", "e"]);
    }

    #[test]
    fn identical_empty_and_total_replacements_work() {
        assert_eq!(
            kinds(&diff_lines(&lines("a\nb"), &lines("a\nb"), 10).unwrap()),
            "=="
        );
        assert_eq!(kinds(&diff_lines(&[], &lines("a"), 10).unwrap()), "+");
        assert_eq!(
            count_changes(&diff_lines(&lines("a\nb"), &lines("c\nd"), 10).unwrap()),
            (2, 2)
        );
        assert!(diff_lines(&[], &[], 10).unwrap().is_empty());
    }

    #[test]
    fn too_large_a_difference_is_refused() {
        let a: Vec<String> = (0..50).map(|i| format!("a{i}")).collect();
        let b: Vec<String> = (0..50).map(|i| format!("b{i}")).collect();
        assert!(diff_lines(&a, &b, 20).is_none());
    }

    #[test]
    fn rows_keep_only_context_around_changes_and_fold_the_rest() {
        let a: Vec<String> = (1..=20).map(|i| i.to_string()).collect();
        let mut b = a.clone();
        b[9] = "TEN".into();
        let rows = to_rows(&diff_lines(&a, &b, 100).unwrap(), 2);
        // 先頭の畳み + 前 2 行 + 削除 + 追加 + 後ろ 2 行 + 末尾の畳み
        assert_eq!(rows.first().map(|r| r.skipped), Some(7));
        assert_eq!(rows.last().map(|r| r.skipped), Some(8));
        assert_eq!(rows.iter().filter(|r| r.kind == Kind::Del).count(), 1);
        let del = rows.iter().find(|r| r.kind == Kind::Del).unwrap();
        assert_eq!(
            (del.old_no, del.new_no, del.text.as_str()),
            (Some(10), None, "10")
        );
        let add = rows.iter().find(|r| r.kind == Kind::Add).unwrap();
        assert_eq!((add.old_no, add.new_no), (None, Some(10)));
    }
}
