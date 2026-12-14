//! Plays a local copy of 2048 through the kitfox daemon (the same socket the CLI uses).
//!
//!   kitfox launch --url http://127.0.0.1:8048/ --viewport 900x760
//!   cargo run --release --example play_2048 -- 300
//!
//! The board is read as ~100 bytes of JSON per move with `eval`, never with screenshots.
//! The player is a small expectimax over the "snake" heuristic; it is demo code, not the point.

use anyhow::{Result, bail};
use kitfox::client::{AutoStart, connect_or_start};
use kitfox::protocol::Request;
use serde_json::Value;
use std::time::Duration;

type Board = [[u32; 4]; 4];

const READ_BOARD: &str = r#"const g=Array.from({length:4},()=>Array(4).fill(0));
document.querySelectorAll('.tile-container .tile').forEach(t=>{const c=t.className;
 const v=+(c.match(/tile-(\d+)\b/)||[])[1];const p=c.match(/tile-position-(\d)-(\d)/);
 if(p)g[p[2]-1][p[1]-1]=Math.max(g[p[2]-1][p[1]-1],v)});
return {g,score:+(document.querySelector('.score-container')?.firstChild?.textContent||0),
 over:!!document.querySelector('.game-message.game-over'),won:!!document.querySelector('.game-message.game-won')}"#;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    fn key(self) -> &'static str {
        match self {
            Dir::Left => "ArrowLeft",
            Dir::Right => "ArrowRight",
            Dir::Up => "ArrowUp",
            Dir::Down => "ArrowDown",
        }
    }
    fn arrow(self) -> &'static str {
        match self {
            Dir::Left => "←",
            Dir::Right => "→",
            Dir::Up => "↑",
            Dir::Down => "↓",
        }
    }
}

fn slide_line(line: [u32; 4]) -> ([u32; 4], u32) {
    let tiles: Vec<u32> = line.iter().copied().filter(|v| *v != 0).collect();
    let mut out = [0u32; 4];
    let (mut gain, mut i, mut o) = (0, 0, 0);
    while i < tiles.len() {
        if i + 1 < tiles.len() && tiles[i] == tiles[i + 1] {
            out[o] = tiles[i] * 2;
            gain += tiles[i] * 2;
            i += 2;
        } else {
            out[o] = tiles[i];
            i += 1;
        }
        o += 1;
    }
    (out, gain)
}

fn slide(b: &Board, d: Dir) -> (Board, u32, bool) {
    let mut n = [[0u32; 4]; 4];
    let mut gain = 0;
    for k in 0..4 {
        let mut line = [0u32; 4];
        for (j, cell) in line.iter_mut().enumerate() {
            *cell = match d {
                Dir::Left => b[k][j],
                Dir::Right => b[k][3 - j],
                Dir::Up => b[j][k],
                Dir::Down => b[3 - j][k],
            };
        }
        let (out, g) = slide_line(line);
        gain += g;
        for (j, v) in out.iter().enumerate() {
            match d {
                Dir::Left => n[k][j] = *v,
                Dir::Right => n[k][3 - j] = *v,
                Dir::Up => n[j][k] = *v,
                Dir::Down => n[3 - j][k] = *v,
            }
        }
    }
    (n, gain, n != *b)
}

/// Snake weights with the big corner bottom-left, plus a bonus for empty cells.
fn heuristic(b: &Board) -> f64 {
    const ORDER: [[i32; 4]; 4] = [[0, 1, 2, 3], [7, 6, 5, 4], [8, 9, 10, 11], [15, 14, 13, 12]];
    let mut s = 0.0;
    let mut empty = 0;
    for i in 0..4 {
        for j in 0..4 {
            s += f64::from(b[i][j]) * 4f64.powf(f64::from(ORDER[i][j]) / 3.0);
            if b[i][j] == 0 {
                empty += 1;
            }
        }
    }
    s * (1.0 + f64::from(empty) * 0.15)
}

const DIRS: [Dir; 4] = [Dir::Down, Dir::Left, Dir::Right, Dir::Up];

fn penalty(d: Dir) -> f64 {
    match d {
        Dir::Up => 0.25,
        Dir::Right => 0.7,
        _ => 1.0,
    }
}

fn best_value(b: &Board) -> f64 {
    DIRS.iter()
        .filter_map(|&d| {
            let (n, g, moved) = slide(b, d);
            moved.then(|| heuristic(&n) * penalty(d) + f64::from(g) * 50.0)
        })
        .fold(0.0, f64::max)
}

/// Depth-2 expectimax: my move, every possible new tile (2: 90%, 4: 10%), my best reply.
fn pick(b: &Board) -> Option<Dir> {
    let mut best: Option<(Dir, f64)> = None;
    for &d in &DIRS {
        let (n, gain, moved) = slide(b, d);
        if !moved {
            continue;
        }
        let empties: Vec<(usize, usize)> = (0..16).map(|k| (k / 4, k % 4)).filter(|&(i, j)| n[i][j] == 0).collect();
        let mut exp = 0.0;
        for &(i, j) in &empties {
            for (v, p) in [(2, 0.9), (4, 0.1)] {
                let mut c = n;
                c[i][j] = v;
                exp += p * best_value(&c);
            }
        }
        let score = if empties.is_empty() { heuristic(&n) } else { exp / empties.len() as f64 } * penalty(d)
            + f64::from(gain) * 50.0;
        if best.is_none_or(|(_, s)| score > s) {
            best = Some((d, score));
        }
    }
    best.map(|(d, _)| d)
}

struct State {
    board: Board,
    score: u64,
    over: bool,
    won: bool,
}

fn parse_state(v: &Value) -> Result<State> {
    let v = &v["value"];
    let mut board = [[0u32; 4]; 4];
    for (i, row) in v["g"].as_array().into_iter().flatten().enumerate().take(4) {
        for (j, c) in row.as_array().into_iter().flatten().enumerate().take(4) {
            board[i][j] = c.as_u64().unwrap_or(0) as u32;
        }
    }
    Ok(State {
        board,
        score: v["score"].as_u64().unwrap_or(0),
        over: v["over"].as_bool().unwrap_or(false),
        won: v["won"].as_bool().unwrap_or(false),
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    let max_moves: u32 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(300);
    let pace = Duration::from_millis(std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(60));
    let mut kf = connect_or_start(&AutoStart::default()).await?;
    let read = Request::Eval { js: READ_BOARD.into() };

    kf.call(&Request::Say { text: "Claude is taking control".into() }).await?;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    kf.call(&Request::Click { target: "New Game".into(), say: Some("click \"New Game\"".into()) }).await?;
    kf.call(&Request::Say { text: "Reading the board as JSON, no screenshots".into() }).await?;
    tokio::time::sleep(Duration::from_millis(900)).await;

    let mut moves = 0;
    while moves < max_moves {
        let st = parse_state(&kf.call(&read).await?)?;
        if st.won {
            kf.call(&Request::Click { target: "Keep going".into(), say: None }).await?;
            continue;
        }
        if st.over {
            break;
        }
        let Some(d) = pick(&st.board) else { break };
        let max = st.board.iter().flatten().max().copied().unwrap_or(0);
        let free = st.board.iter().flatten().filter(|v| **v == 0).count();
        let caption =
            format!("{}  {:?}  ·  best tile {max}  ·  {free} free  ·  score {}", d.arrow(), d, st.score).to_lowercase();
        kf.call(&Request::Press { keys: vec![d.key().into()], say: Some(caption) }).await?;
        moves += 1;
        tokio::time::sleep(pace).await;
    }
    let st = parse_state(&kf.call(&read).await?)?;
    let max = st.board.iter().flatten().max().copied().unwrap_or(0);
    let done = format!("Done: {max} tile · score {} · {moves} moves", st.score);
    kf.call(&Request::Say { text: done.clone() }).await?;
    println!("{done}{}", if st.over { " (game over)" } else { "" });
    if moves == 0 {
        bail!("no moves made: is the 2048 page open in the kitfox tab?");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slides_and_merges() {
        assert_eq!(slide_line([2, 2, 2, 2]), ([4, 4, 0, 0], 8));
        assert_eq!(slide_line([0, 2, 0, 2]), ([4, 0, 0, 0], 4));
        let b = [[2, 0, 0, 2], [0; 4], [0; 4], [0; 4]];
        assert_eq!(slide(&b, Dir::Right).0[0], [0, 0, 0, 4]);
        assert!(!slide(&[[2, 4, 8, 16], [0; 4], [0; 4], [0; 4]], Dir::Left).2);
    }
}
