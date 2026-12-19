//! Natural cubic spline through the ten equaliser bands for the response graph.
//! Ported from webamp (EqualizerWindow/spline.js, itself after morganherlocker/cubic-spline).

pub fn spline(xs: &[f32], ys: &[f32]) -> Vec<f32> {
    let ks = natural_ks(xs, ys);
    let max_x = *xs.last().unwrap();
    let mut out = Vec::new();
    let mut i = 1;
    let mut x = 0.0f32;
    while x <= max_x {
        while xs[i] < x {
            i += 1;
        }
        let t = (x - xs[i - 1]) / (xs[i] - xs[i - 1]);
        let a = ks[i - 1] * (xs[i] - xs[i - 1]) - (ys[i] - ys[i - 1]);
        let b = -ks[i] * (xs[i] - xs[i - 1]) + (ys[i] - ys[i - 1]);
        out.push((1.0 - t) * ys[i - 1] + t * ys[i] + t * (1.0 - t) * (a * (1.0 - t) + b * t));
        x += 1.0;
    }
    out
}

fn natural_ks(xs: &[f32], ys: &[f32]) -> Vec<f32> {
    let n = xs.len() - 1;
    let mut m = vec![vec![0.0f32; n + 2]; n + 1];
    for i in 1..n {
        m[i][i - 1] = 1.0 / (xs[i] - xs[i - 1]);
        m[i][i] = 2.0 * (1.0 / (xs[i] - xs[i - 1]) + 1.0 / (xs[i + 1] - xs[i]));
        m[i][i + 1] = 1.0 / (xs[i + 1] - xs[i]);
        m[i][n + 1] = 3.0
            * ((ys[i] - ys[i - 1]) / ((xs[i] - xs[i - 1]) * (xs[i] - xs[i - 1]))
                + (ys[i + 1] - ys[i]) / ((xs[i + 1] - xs[i]) * (xs[i + 1] - xs[i])));
    }
    m[0][0] = 2.0 / (xs[1] - xs[0]);
    m[0][1] = 1.0 / (xs[1] - xs[0]);
    m[0][n + 1] = 3.0 * (ys[1] - ys[0]) / ((xs[1] - xs[0]) * (xs[1] - xs[0]));
    m[n][n - 1] = 1.0 / (xs[n] - xs[n - 1]);
    m[n][n] = 2.0 / (xs[n] - xs[n - 1]);
    m[n][n + 1] = 3.0 * (ys[n] - ys[n - 1]) / ((xs[n] - xs[n - 1]) * (xs[n] - xs[n - 1]));
    solve(m)
}

fn solve(mut m: Vec<Vec<f32>>) -> Vec<f32> {
    let rows = m.len();
    for k in 0..rows {
        let mut i_max = 0;
        let mut val = f32::NEG_INFINITY;
        for i in k..rows {
            if m[i][k] > val {
                i_max = i;
                val = m[i][k];
            }
        }
        m.swap(k, i_max);
        for i in k + 1..rows {
            for j in k + 1..rows + 1 {
                m[i][j] -= m[k][j] * (m[i][k] / m[k][k]);
            }
            m[i][k] = 0.0;
        }
    }
    let mut ks = vec![0.0f32; rows];
    for i in (0..rows).rev() {
        let v = m[i][rows] / m[i][i];
        ks[i] = v;
        for j in (0..i).rev() {
            m[j][rows] -= m[j][i] * v;
            m[j][i] = 0.0;
        }
    }
    ks
}
