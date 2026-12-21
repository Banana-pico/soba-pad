//! サイドバー(左・幅 240): 開いているファイルの一覧と、フォルダのツリー。寸法・配色は現行 CSS(#sidebar / .sb-*)に合わせる。

use std::path::{Path, PathBuf};

use sobapad_core::dirs;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

use crate::app::App;
use crate::dialogs;
use crate::gfx::{Pal, rgb};
use crate::hover::Hover;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Dir,
    File,
    Note,
}

#[derive(Clone)]
pub struct Node {
    pub path: PathBuf,
    pub name: String,
    pub kind: NodeKind,
    pub depth: usize,
    pub expanded: bool,
}

#[derive(Default)]
pub struct Sidebar {
    pub open: bool,
    pub root: Option<PathBuf>,
    /// 表示順に平らにしたツリー(展開すると直後に子が入る)
    pub nodes: Vec<Node>,
    pub scroll: usize,
}

/// 一覧を読む(フォルダ → ファイルの順。件数が多いときは打ち切りの注記を末尾に足す)
fn children(dir: &Path, depth: usize) -> Vec<Node> {
    match dirs::list(dir) {
        Ok((entries, truncated)) => {
            let mut v: Vec<Node> = entries
                .into_iter()
                .map(|e| Node {
                    path: dir.join(&e.name),
                    name: e.name,
                    kind: if e.is_dir {
                        NodeKind::Dir
                    } else {
                        NodeKind::File
                    },
                    depth,
                    expanded: false,
                })
                .collect();
            if truncated {
                v.push(note(
                    "件数が多いため、先頭の一部だけを表示しています",
                    depth,
                ));
            }
            if v.is_empty() && depth == 0 {
                v.push(note("空のフォルダです", 0));
            }
            v
        }
        Err(e) => vec![note(&format!("読めません: {e}"), depth)],
    }
}

fn note(text: &str, depth: usize) -> Node {
    Node {
        path: PathBuf::new(),
        name: text.to_string(),
        kind: NodeKind::Note,
        depth,
        expanded: false,
    }
}

impl Sidebar {
    pub fn set_root(&mut self, root: PathBuf) {
        self.nodes = children(&root, 0);
        self.root = Some(root);
        self.scroll = 0;
    }

    /// 行 `i` が折りたたみ可能なフォルダなら開閉する(初めて開くときに中身を読む)
    pub fn toggle(&mut self, i: usize) {
        let Some(n) = self.nodes.get(i).cloned() else {
            return;
        };
        if n.kind != NodeKind::Dir {
            return;
        }
        if n.expanded {
            let end = self.nodes[i + 1..]
                .iter()
                .position(|x| x.depth <= n.depth)
                .map(|k| i + 1 + k)
                .unwrap_or(self.nodes.len());
            self.nodes.drain(i + 1..end);
        } else {
            let kids = children(&n.path, n.depth + 1);
            self.nodes.splice(i + 1..i + 1, kids);
        }
        self.nodes[i].expanded = !n.expanded;
    }
}

struct Geo {
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
    tab_rows: usize,
    tabs_top: f32,
    tree_head: f32,
    root_y: f32,
    tree_top: f32,
}

const ROW: f32 = 22.0;

impl App {
    pub fn sidebar_w(&self) -> f32 {
        if self.sidebar.open {
            240.0 * self.g.scale
        } else {
            0.0
        }
    }

    /// エディタ領域の左端(サイドバーを開いていればその右)
    pub fn ed_left(&self) -> f32 {
        self.sidebar_w()
    }

    fn sb_geo(&self) -> Geo {
        let sc = self.g.scale;
        let (y0, y1) = (self.g.top_px, self.work_bottom());
        let tab_rows = self
            .docs
            .len()
            .min((((y1 - y0) * 0.3) / (ROW * sc)).max(1.0) as usize);
        let tabs_top = y0 + 26.0 * sc;
        let tree_head = tabs_top + tab_rows as f32 * ROW * sc + 4.0 * sc;
        let root_y = tree_head + 26.0 * sc;
        Geo {
            x0: 0.0,
            x1: self.sidebar_w(),
            y0,
            y1,
            tab_rows,
            tabs_top,
            tree_head,
            root_y,
            tree_top: root_y + 22.0 * sc,
        }
    }

    fn tree_rows(&self, g: &Geo) -> usize {
        (((g.y1 - g.tree_top) / (ROW * self.g.scale)) as usize).max(1)
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar.open = !self.sidebar.open;
        if self.sidebar.open
            && self.sidebar.root.is_none()
            && let Some(dir) = self.doc().path.as_deref().and_then(Path::parent)
        {
            self.sidebar.set_root(dir.to_path_buf());
        }
        self.reveal();
    }

    pub fn pick_folder(&mut self) {
        if let Some(dir) = dialogs::pick_folder(self.hwnd) {
            self.sidebar.set_root(dir);
            self.invalidate();
        }
    }

    pub fn sidebar_hover(&self, x: f32, y: f32) -> Option<Hover> {
        if !self.sidebar.open || x >= self.sidebar_w() {
            return None;
        }
        let (g, sc) = (self.sb_geo(), self.g.scale);
        if y < g.y0 || y >= g.y1 {
            return None;
        }
        if y >= g.tabs_top && y < g.tabs_top + g.tab_rows as f32 * ROW * sc {
            let i = ((y - g.tabs_top) / (ROW * sc)) as usize;
            return Some(if x >= g.x1 - 24.0 * sc {
                Hover::SbTabClose(i)
            } else {
                Hover::SbTab(i)
            });
        }
        if y >= g.tree_head && y < g.root_y && x >= g.x1 - 110.0 * sc {
            return Some(Hover::SbPick);
        }
        if y >= g.tree_top {
            let row = self.sidebar.scroll + ((y - g.tree_top) / (ROW * sc)) as usize;
            if row < self.sidebar.nodes.len() && self.sidebar.nodes[row].kind != NodeKind::Note {
                return Some(Hover::SbRow(row));
            }
        }
        Some(Hover::None)
    }

    pub fn sidebar_tip(&self, h: Hover) -> Option<String> {
        match h {
            Hover::SbTab(i) => {
                let d = self.docs.get(i)?;
                Some(
                    d.path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "(未保存)".into()),
                )
            }
            Hover::SbRow(i) => Some(self.sidebar.nodes.get(i)?.path.display().to_string()),
            _ => None,
        }
    }

    pub fn sidebar_click(&mut self, x: f32, y: f32) -> bool {
        let Some(h) = self.sidebar_hover(x, y) else {
            return false;
        };
        match h {
            Hover::SbTab(i) => self.switch(i),
            Hover::SbTabClose(i) => {
                self.close_tab(i);
            }
            Hover::SbPick => self.pick_folder(),
            Hover::SbRow(i) => match self.sidebar.nodes[i].kind {
                NodeKind::Dir => {
                    self.sidebar.toggle(i);
                    self.invalidate();
                }
                NodeKind::File => {
                    let p = self.sidebar.nodes[i].path.clone();
                    self.open_path(&p);
                }
                NodeKind::Note => {}
            },
            _ => {}
        }
        true
    }

    pub fn sidebar_wheel(&mut self, rows: isize) -> bool {
        if !self.sidebar.open || self.mouse.0 >= self.sidebar_w() {
            return false;
        }
        let g = self.sb_geo();
        let max = self.sidebar.nodes.len().saturating_sub(self.tree_rows(&g));
        self.sidebar.scroll = (self.sidebar.scroll as isize + rows).clamp(0, max as isize) as usize;
        self.invalidate();
        true
    }

    pub fn draw_sidebar(&self, rt: &ID2D1HwndRenderTarget, p: &Pal) {
        if !self.sidebar.open {
            return;
        }
        let (g, sc) = (self.sb_geo(), self.g.scale);
        let rh = ROW * sc;
        unsafe {
            let br = |c: u32, a: f32| rt.CreateSolidColorBrush(&rgb(c, a), None).unwrap();
            let (b_bg, b_border, b_text, b_muted, b_accent) = (
                br(p.bg, 1.0),
                br(p.border, 1.0),
                br(p.text, 1.0),
                br(p.muted, 1.0),
                br(p.accent, 1.0),
            );
            let b_cur = br(p.accent, 0.18);
            let area = D2D_RECT_F {
                left: g.x0,
                top: g.y0,
                right: g.x1,
                bottom: g.y1,
            };
            rt.FillRectangle(&area, &b_bg);
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: g.x1 - 1.0,
                    top: g.y0,
                    right: g.x1,
                    bottom: g.y1,
                },
                &b_border,
            );
            rt.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED);
            self.ui_text(
                rt,
                "開いているファイル",
                8.0 * sc,
                g.y0 + 14.0 * sc,
                &b_text,
            );
            for i in 0..g.tab_rows {
                let y = g.tabs_top + i as f32 * rh;
                let band = D2D_RECT_F {
                    left: g.x0,
                    top: y,
                    right: g.x1 - 1.0,
                    bottom: y + rh,
                };
                if i == self.active {
                    rt.FillRectangle(&band, &b_cur);
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: g.x0,
                            top: y,
                            right: g.x0 + 3.0 * sc,
                            bottom: y + rh,
                        },
                        &b_accent,
                    );
                } else if matches!(self.hover, Hover::SbTab(j) | Hover::SbTabClose(j) if j == i) {
                    rt.FillRectangle(&band, &b_border);
                }
                let yc = y + rh / 2.0;
                rt.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: g.x0,
                        top: y,
                        right: g.x1 - 26.0 * sc,
                        bottom: y + rh,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
                self.ui_text(rt, &self.tab_title(i), 8.0 * sc, yc, &b_text);
                rt.PopAxisAlignedClip();
                if self.hover == Hover::SbTabClose(i) {
                    let cb = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: g.x1 - 24.0 * sc,
                            top: yc - 9.0 * sc,
                            right: g.x1 - 6.0 * sc,
                            bottom: yc + 9.0 * sc,
                        },
                        radiusX: 4.0 * sc,
                        radiusY: 4.0 * sc,
                    };
                    rt.FillRoundedRectangle(&cb, &b_border);
                }
                self.ui_text(rt, "\u{00d7}", g.x1 - 20.0 * sc, yc, &b_muted);
            }
            // フォルダの見出しと「フォルダを選ぶ…」ボタン
            self.ui_text(rt, "フォルダ", 8.0 * sc, g.tree_head + 14.0 * sc, &b_text);
            let label = "フォルダを選ぶ…";
            let bw = self.ui_width(label) + 16.0 * sc;
            let bx = g.x1 - 8.0 * sc - bw;
            let btn = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bx,
                    top: g.tree_head + 4.0 * sc,
                    right: bx + bw,
                    bottom: g.tree_head + 24.0 * sc,
                },
                radiusX: 4.0 * sc,
                radiusY: 4.0 * sc,
            };
            if self.hover == Hover::SbPick {
                rt.FillRoundedRectangle(&btn, &b_border);
            }
            rt.DrawRoundedRectangle(&btn, &b_border, 1.0, None);
            self.ui_text(rt, label, bx + 8.0 * sc, g.tree_head + 14.0 * sc, &b_text);
            if let Some(root) = &self.sidebar.root {
                rt.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: g.x0,
                        top: g.root_y,
                        right: g.x1 - 8.0 * sc,
                        bottom: g.root_y + 20.0 * sc,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
                self.ui_text(
                    rt,
                    &root.display().to_string(),
                    8.0 * sc,
                    g.root_y + 10.0 * sc,
                    &b_muted,
                );
                rt.PopAxisAlignedClip();
            } else {
                self.ui_text(
                    rt,
                    "「フォルダを選ぶ…」でフォルダを開きます",
                    8.0 * sc,
                    g.tree_top + 10.0 * sc,
                    &b_muted,
                );
            }
            // ツリー
            for i in 0..self.tree_rows(&g) {
                let row = self.sidebar.scroll + i;
                let Some(n) = self.sidebar.nodes.get(row) else {
                    break;
                };
                let y = g.tree_top + i as f32 * rh;
                let yc = y + rh / 2.0;
                if self.hover == Hover::SbRow(row) {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: g.x0,
                            top: y,
                            right: g.x1 - 1.0,
                            bottom: y + rh,
                        },
                        &b_border,
                    );
                }
                let x = (6.0 + n.depth as f32 * 12.0) * sc;
                rt.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: g.x0,
                        top: y,
                        right: g.x1 - 4.0 * sc,
                        bottom: y + rh,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
                if n.kind == NodeKind::Note {
                    self.ui_text(rt, &n.name, x, yc, &b_muted);
                } else {
                    let icon = match (n.kind, n.expanded) {
                        (NodeKind::Dir, true) => "\u{25be}",
                        (NodeKind::Dir, false) => "\u{25b8}",
                        _ => "\u{00b7}",
                    };
                    self.ui_text(rt, icon, x + 2.0 * sc, yc, &b_muted);
                    self.ui_text(rt, &n.name, x + 18.0 * sc, yc, &b_text);
                }
                rt.PopAxisAlignedClip();
            }
            rt.PopAxisAlignedClip();
        }
    }
}

impl App {
    /// サイドバーのツリーのスクロールバー用の情報
    pub(crate) fn sidebar_bar(&self) -> Option<crate::vscroll::Bar> {
        if !self.sidebar.open {
            return None;
        }
        let g = self.sb_geo();
        let (rows, total) = (self.tree_rows(&g), self.sidebar.nodes.len());
        (total > rows).then_some(crate::vscroll::Bar {
            right: g.x1,
            top: g.tree_top,
            bottom: g.y1,
            total: total as f32,
            view: rows as f32,
            off: self.sidebar.scroll as f32,
        })
    }

    pub(crate) fn sidebar_bar_set(&mut self, off: f32) {
        let g = self.sb_geo();
        let max = self.sidebar.nodes.len().saturating_sub(self.tree_rows(&g));
        self.sidebar.scroll = (off.round().max(0.0) as usize).min(max);
        self.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_expands_lazily_and_collapses_by_removing_descendants() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("sub/inner")).unwrap();
        std::fs::write(d.path().join("sub/a.txt"), "x").unwrap();
        std::fs::write(d.path().join("top.txt"), "x").unwrap();
        let mut s = Sidebar::default();
        s.set_root(d.path().to_path_buf());
        // フォルダが先、ファイルが後
        assert_eq!(
            s.nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
            ["sub", "top.txt"]
        );
        s.toggle(0);
        assert_eq!(
            s.nodes
                .iter()
                .map(|n| (n.name.as_str(), n.depth))
                .collect::<Vec<_>>(),
            [("sub", 0), ("inner", 1), ("a.txt", 1), ("top.txt", 0)]
        );
        s.toggle(1); // 空のフォルダを開く: 注記は深さ 0 でのみ出る
        s.toggle(1);
        s.toggle(0); // 閉じると子孫がすべて消える
        assert_eq!(s.nodes.len(), 2);
        assert!(!s.nodes[0].expanded);
    }
}
