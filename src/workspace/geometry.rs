//! 分屏树和窗口像素坐标。布局计算只依赖目标区域、焦点与最小窗格尺寸。
use super::DIVIDER;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Rect {
    pub(super) x: usize,
    pub(super) y: usize,
    pub(super) w: usize,
    pub(super) h: usize,
}
impl Rect {
    pub(super) fn contains(self, x: f64, y: f64) -> bool {
        x.is_finite()
            && y.is_finite()
            && x >= self.x as f64
            && y >= self.y as f64
            && x < (self.x + self.w) as f64
            && y < (self.y + self.h) as f64
    }
    pub(super) fn visible(self) -> bool {
        self.w > 0 && self.h > 0
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Axis {
    Across,
    Down,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Node {
    Leaf(u64),
    Split { axis: Axis, ratio: u16, left: Box<Node>, right: Box<Node> },
}
#[derive(Clone)]
pub(super) struct Divider {
    pub(super) rect: Rect,
    pub(super) area: Rect,
    pub(super) path: Vec<bool>,
    pub(super) axis: Axis,
}
impl Node {
    pub(super) fn rename(&mut self, old: u64, new: u64) {
        match self {
            Self::Leaf(id) => {
                if *id == old {
                    *id = new
                }
            }
            Self::Split { left, right, .. } => {
                left.rename(old, new);
                right.rename(old, new);
            }
        }
    }
    /// 选择关闭后会填补原位置的兄弟子树，从靠近分隔线的一侧开始。
    pub(super) fn sibling_leaf(&self, id: u64) -> Option<u64> {
        let Self::Split { axis, left, right, .. } = self else { return None };
        if **left == Self::Leaf(id) {
            return Some(right.first());
        }
        if **right == Self::Leaf(id) {
            let mut node = left.as_ref();
            while let Self::Split { axis: dir, left: a, right: b, .. } = node {
                node = if dir == axis { b } else { a };
            }
            return Some(node.first());
        }
        left.sibling_leaf(id).or_else(|| right.sibling_leaf(id))
    }

    pub(super) fn first(&self) -> u64 {
        match self {
            Self::Leaf(id) => *id,
            Self::Split { left, .. } => left.first(),
        }
    }
    pub(super) fn contains(&self, id: u64) -> bool {
        match self {
            Self::Leaf(p) => *p == id,
            Self::Split { left, right, .. } => left.contains(id) || right.contains(id),
        }
    }
    pub(super) fn leaves(&self, out: &mut Vec<u64>) {
        match self {
            Self::Leaf(id) => out.push(*id),
            Self::Split { left, right, .. } => {
                left.leaves(out);
                right.leaves(out)
            }
        }
    }
    pub(super) fn split(&mut self, id: u64, new: u64, axis: Axis) -> bool {
        match self {
            Self::Leaf(old) if *old == id => {
                *self =
                    Self::Split { axis, ratio: 500, left: Box::new(Self::Leaf(id)), right: Box::new(Self::Leaf(new)) };
                true
            }
            Self::Split { left, right, .. } => left.split(id, new, axis) || right.split(id, new, axis),
            _ => false,
        }
    }
    pub(super) fn remove(self, id: u64) -> Option<Self> {
        match self {
            Self::Leaf(old) => {
                if old == id {
                    None
                } else {
                    Some(Self::Leaf(old))
                }
            }
            Self::Split { axis, ratio, left, right } => match (left.remove(id), right.remove(id)) {
                (Some(left), Some(right)) => {
                    Some(Self::Split { axis, ratio, left: Box::new(left), right: Box::new(right) })
                }
                (one, None) | (None, one) => one,
            },
        }
    }
    pub(super) fn ratio(&mut self, path: &[bool], value: u16) {
        if let Self::Split { ratio, left, right, .. } = self {
            if let Some((head, tail)) = path.split_first() {
                if *head { right.ratio(tail, value) } else { left.ratio(tail, value) }
            } else {
                *ratio = value.clamp(150, 850)
            }
        }
    }
    pub(super) fn layout(
        &self,
        area: Rect,
        focus: u64,
        min: (usize, usize),
        path: &mut Vec<bool>,
        panes: &mut Vec<(u64, Rect)>,
        dividers: &mut Vec<Divider>,
    ) {
        match self {
            Self::Leaf(id) => panes.push((*id, area)),
            Self::Split { axis, ratio, left, right } => {
                let size = if *axis == Axis::Across { area.w } else { area.h };
                let minimum = if *axis == Axis::Across { min.0 } else { min.1 };
                if size < minimum * 2 + DIVIDER {
                    let node = if right.contains(focus) { right } else { left };
                    node.layout(area, focus, min, path, panes, dividers);
                    return;
                }
                let usable = size - DIVIDER;
                let first = (usable * usize::from(*ratio) / 1000).clamp(minimum, usable - minimum);
                let (a, b, line) = if *axis == Axis::Across {
                    (
                        Rect { w: first, ..area },
                        Rect { x: area.x + first + DIVIDER, w: usable - first, ..area },
                        Rect { x: area.x + first, w: DIVIDER, ..area },
                    )
                } else {
                    (
                        Rect { h: first, ..area },
                        Rect { y: area.y + first + DIVIDER, h: usable - first, ..area },
                        Rect { y: area.y + first, h: DIVIDER, ..area },
                    )
                };
                dividers.push(Divider { rect: line, area, path: path.clone(), axis: *axis });
                path.push(false);
                left.layout(a, focus, min, path, panes, dividers);
                path.pop();
                path.push(true);
                right.layout(b, focus, min, path, panes, dividers);
                path.pop();
            }
        }
    }
}
