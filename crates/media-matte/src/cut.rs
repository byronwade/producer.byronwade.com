//! Minimum cut between "object" and "background", by growing two search trees
//! (Boykov and Kolmogorov, 2004). Made for the many small links of a picture.
use std::collections::VecDeque;

const NONE: u32 = u32::MAX;
const ROOT: u32 = u32::MAX - 1;
const ORPHAN: u32 = u32::MAX - 2;

struct Node {
    first: u32,
    parent: u32,
    seen: u32,
    dist: u32,
    /// Spare flow to the object side when positive, to the background side when negative.
    ends: i32,
    ground: bool,
}

pub struct Graph {
    nodes: Vec<Node>,
    /// (goes to, next link of the same node, capacity). Links come in pairs, forward and back.
    links: Vec<(u32, u32, i32)>,
}

impl Graph {
    pub fn new(nodes: usize) -> Graph {
        Graph {
            nodes: (0..nodes).map(|_| Node { first: NONE, parent: NONE, seen: 0, dist: 0, ends: 0, ground: false }).collect(),
            links: Vec::with_capacity(nodes * 8),
        }
    }
    /// Positive pulls the node to the object, negative to the background.
    pub fn pull(&mut self, node: usize, strength: i32) {
        self.nodes[node].ends += strength;
    }
    /// The cost of putting these two on different sides.
    pub fn link(&mut self, a: usize, b: usize, cost: i32) {
        for (from, to) in [(a, b), (b, a)] {
            let id = self.links.len() as u32;
            self.links.push((to as u32, self.nodes[from].first, cost));
            self.nodes[from].first = id;
        }
    }

    fn links_of(&self, i: usize) -> impl Iterator<Item = u32> + '_ {
        let mut a = self.nodes[i].first;
        std::iter::from_fn(move || {
            (a != NONE).then(|| {
                let now = a;
                a = self.links[a as usize].1;
                now
            })
        })
    }

    /// Solve, and return true for every node on the object side.
    pub fn solve(mut self) -> Vec<bool> {
        let mut active: VecDeque<usize> = VecDeque::new();
        for (i, n) in self.nodes.iter_mut().enumerate().filter(|n| n.1.ends != 0) {
            n.ground = n.ends < 0;
            n.parent = ROOT;
            n.dist = 1;
            active.push_back(i);
        }
        let mut orphans: VecDeque<usize> = VecDeque::new();
        let mut time = 0;
        while let Some(&i) = active.front() {
            if self.nodes[i].parent == NONE {
                active.pop_front();
                continue;
            }
            let Some(middle) = self.grow(i, &mut active) else {
                active.pop_front();
                continue;
            };
            time += 1;
            self.push(middle, &mut orphans);
            while let Some(o) = orphans.pop_front() {
                self.adopt(o, time, &mut orphans, &mut active);
            }
        }
        self.nodes.iter().map(|n| n.parent != NONE && !n.ground).collect()
    }

    /// Spread the tree from `i`. Returns the link where the two trees meet, object side first.
    fn grow(&mut self, i: usize, active: &mut VecDeque<usize>) -> Option<u32> {
        let (ground, seen, dist) = (self.nodes[i].ground, self.nodes[i].seen, self.nodes[i].dist);
        let mut a = self.nodes[i].first;
        while a != NONE {
            let (to, next, _) = self.links[a as usize];
            let open = if ground { self.links[(a ^ 1) as usize].2 } else { self.links[a as usize].2 };
            if open > 0 {
                let j = &mut self.nodes[to as usize];
                if j.parent == NONE {
                    (j.ground, j.parent, j.seen, j.dist) = (ground, a ^ 1, seen, dist + 1);
                    active.push_back(to as usize);
                } else if j.ground != ground {
                    return Some(if ground { a ^ 1 } else { a });
                } else if j.seen <= seen && j.dist > dist {
                    (j.parent, j.seen, j.dist) = (a ^ 1, seen, dist + 1);
                }
            }
            a = next;
        }
        None
    }

    fn push(&mut self, middle: u32, orphans: &mut VecDeque<usize>) {
        let starts = [self.links[(middle ^ 1) as usize].0 as usize, self.links[middle as usize].0 as usize];
        let mut most = self.links[middle as usize].2;
        for (side, start) in starts.into_iter().enumerate() {
            let mut i = start;
            while self.nodes[i].parent != ROOT {
                let p = self.nodes[i].parent;
                most = most.min(self.links[(if side == 0 { p ^ 1 } else { p }) as usize].2);
                i = self.links[p as usize].0 as usize;
            }
            most = most.min(self.nodes[i].ends.abs());
        }
        self.links[middle as usize].2 -= most;
        self.links[(middle ^ 1) as usize].2 += most;
        for (side, start) in starts.into_iter().enumerate() {
            let mut i = start;
            while self.nodes[i].parent != ROOT {
                let p = self.nodes[i].parent;
                let down = if side == 0 { p ^ 1 } else { p };
                self.links[(down ^ 1) as usize].2 += most;
                self.links[down as usize].2 -= most;
                if self.links[down as usize].2 == 0 {
                    self.nodes[i].parent = ORPHAN;
                    orphans.push_front(i);
                }
                i = self.links[p as usize].0 as usize;
            }
            let n = &mut self.nodes[i];
            n.ends += if side == 0 { -most } else { most };
            if n.ends == 0 {
                n.parent = ORPHAN;
                orphans.push_front(i);
            }
        }
    }

    fn adopt(&mut self, i: usize, time: u32, orphans: &mut VecDeque<usize>, active: &mut VecDeque<usize>) {
        let ground = self.nodes[i].ground;
        let mut best = (u32::MAX, NONE);
        let around: Vec<u32> = self.links_of(i).collect();
        let open = |g: &Graph, a: u32| g.links[(if ground { a } else { a ^ 1 }) as usize].2 > 0;
        for &a in &around {
            let j = self.links[a as usize].0 as usize;
            if !open(self, a) || self.nodes[j].ground != ground || self.nodes[j].parent == NONE {
                continue;
            }
            // Walk to the root to be sure this neighbor is still connected.
            let (mut k, mut d) = (j, 0u32);
            let joined = loop {
                let n = &mut self.nodes[k];
                if n.seen == time {
                    d += n.dist;
                    break true;
                }
                d += 1;
                match n.parent {
                    ROOT => {
                        (n.seen, n.dist) = (time, 1);
                        break true;
                    }
                    ORPHAN | NONE => break false,
                    p => k = self.links[p as usize].0 as usize,
                }
            };
            if joined {
                if d < best.0 {
                    best = (d, a);
                }
                k = j;
                while self.nodes[k].seen != time {
                    (self.nodes[k].seen, self.nodes[k].dist) = (time, d);
                    d -= 1;
                    k = self.links[self.nodes[k].parent as usize].0 as usize;
                }
            }
        }
        if best.1 != NONE {
            let n = &mut self.nodes[i];
            (n.parent, n.seen, n.dist) = (best.1, time, best.0 + 1);
            return;
        }
        for &a in &around {
            let j = self.links[a as usize].0 as usize;
            let p = self.nodes[j].parent;
            if self.nodes[j].ground != ground || p == NONE {
                continue;
            }
            if open(self, a) {
                active.push_back(j);
            }
            if p != ROOT && p != ORPHAN && self.links[p as usize].0 as usize == i {
                self.nodes[j].parent = ORPHAN;
                orphans.push_back(j);
            }
        }
        self.nodes[i].parent = NONE;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Dice;

    /// Every small graph's answer must cost the same as the best of all possible answers.
    #[test]
    fn matches_a_full_search() {
        let mut dice = Dice(7);
        for _ in 0..400 {
            let n = 3 + dice.next(8);
            let pulls: Vec<i32> = (0..n).map(|_| dice.next(41) as i32 - 20).collect();
            let links: Vec<(usize, usize, i32)> = (0..n * 2).map(|_| (dice.next(n), dice.next(n), dice.next(15) as i32)).filter(|l| l.0 != l.1).collect();
            let mut g = Graph::new(n);
            pulls.iter().enumerate().for_each(|(i, p)| g.pull(i, *p));
            links.iter().for_each(|l| g.link(l.0, l.1, l.2));
            let cost = |on: &dyn Fn(usize) -> bool| -> i32 {
                (0..n).map(|i| if on(i) { (-pulls[i]).max(0) } else { pulls[i].max(0) }).sum::<i32>()
                    + links.iter().map(|l| if on(l.0) != on(l.1) { l.2 } else { 0 }).sum::<i32>()
            };
            let best = (0..1u32 << n).map(|m| cost(&|i| m >> i & 1 == 1)).min().unwrap();
            let got = g.solve();
            assert_eq!(cost(&|i| got[i]), best);
        }
    }
}
