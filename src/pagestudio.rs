//! PdfPageStudio 的核心：页面编辑计划、范围解析、按计划保存。
//!
//! 所有删除/保留/移动只改内存中的“原页码顺序”，原 PDF 直到点保存才写入。

use crate::i18n::tr;
use crate::tf;
use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
struct PlanState {
    /// 原页序号（0-based）按当前显示顺序排列。
    order: Vec<usize>,
    /// 当前选中的页面用原始页序号表示，移动页面后选择仍然跟着原页。
    selected: BTreeSet<usize>,
}

#[derive(Clone, Debug)]
struct HistoryEntry {
    state: PlanState,
    label: String,
}

#[derive(Clone, Debug)]
pub struct PagePlan {
    total: usize,
    state: PlanState,
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
}

impl PagePlan {
    pub fn new(total: usize) -> Self {
        Self {
            total,
            state: PlanState {
                order: (0..total).collect(),
                selected: BTreeSet::new(),
            },
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn total(&self) -> usize {
        self.total
    }

    pub fn order(&self) -> &[usize] {
        &self.state.order
    }

    pub fn selected(&self) -> &BTreeSet<usize> {
        &self.state.selected
    }

    pub fn position_of(&self, original: usize) -> Option<usize> {
        self.state.order.iter().position(|&p| p == original)
    }

    pub fn is_modified(&self) -> bool {
        self.state
            .order
            .iter()
            .enumerate()
            .any(|(i, &original)| i != original)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 操作记录：未撤销的按时间正序，已撤销的标在后面。
    pub fn history(&self) -> Vec<String> {
        let mut v: Vec<String> = self.undo.iter().map(|e| e.label.clone()).collect();
        for e in self.redo.iter().rev() {
            v.push(tf!("{}（已撤销）", e.label));
        }
        v
    }

    fn apply(&mut self, new_order: Vec<usize>, new_selected: BTreeSet<usize>, label: String) -> bool {
        let new_state = PlanState {
            order: new_order,
            selected: new_selected,
        };
        if new_state == self.state {
            return false;
        }
        let prev = std::mem::replace(&mut self.state, new_state);
        self.undo.push(HistoryEntry { state: prev, label });
        self.redo.clear();
        true
    }

    // ---------- 选择（不进撤销历史） ----------

    pub fn clear_selection(&mut self) {
        self.state.selected.clear();
    }

    pub fn select_positions(&mut self, positions: &[usize]) {
        self.state.selected = positions
            .iter()
            .filter_map(|&i| self.state.order.get(i).copied())
            .collect();
    }

    pub fn toggle_original(&mut self, original: usize) {
        if !self.state.selected.remove(&original) {
            if self.state.order.contains(&original) {
                self.state.selected.insert(original);
            }
        }
    }

    pub fn toggle_position(&mut self, position: usize) {
        if let Some(&original) = self.state.order.get(position) {
            self.toggle_original(original);
        }
    }

    pub fn select_all(&mut self) {
        self.state.selected = self.state.order.iter().copied().collect();
    }

    pub fn invert_selection(&mut self) {
        let order: BTreeSet<usize> = self.state.order.iter().copied().collect();
        self.state.selected = order
            .difference(&self.state.selected)
            .copied()
            .collect();
    }

    // ---------- 页面编辑 ----------

    pub fn delete_selected(&mut self) -> std::result::Result<bool, String> {
        if self.state.selected.is_empty() {
            return Err(tr("请先选择要删除的页面").into());
        }
        let n = self.state.selected.len();
        let order: Vec<usize> = self
            .state
            .order
            .iter()
            .copied()
            .filter(|p| !self.state.selected.contains(p))
            .collect();
        if order.is_empty() {
            return Err(tr("至少保留 1 页，不能删除全部页面").into());
        }
        Ok(self.apply(order, BTreeSet::new(), tf!("删除所选 {} 页", n)))
    }

    pub fn keep_only_selected(&mut self) -> std::result::Result<bool, String> {
        if self.state.selected.is_empty() {
            return Err(tr("请先选择要保留的页面").into());
        }
        let order: Vec<usize> = self
            .state
            .order
            .iter()
            .copied()
            .filter(|p| self.state.selected.contains(p))
            .collect();
        let kept = order.len();
        let removed = self.state.order.len().saturating_sub(kept);
        Ok(self.apply(
            order,
            BTreeSet::new(),
            tf!("仅保留所选 {} 页（删除 {} 页）", kept, removed),
        ))
    }

    pub fn move_selected_to_start(&mut self) -> std::result::Result<bool, String> {
        if self.state.selected.is_empty() {
            return Err(tr("请先选择要移动的页面").into());
        }
        let moving: Vec<usize> = self
            .state
            .order
            .iter()
            .copied()
            .filter(|p| self.state.selected.contains(p))
            .collect();
        let n = moving.len();
        if n == self.state.order.len() {
            return Ok(false);
        }
        let mut order = moving;
        order.extend(
            self.state
                .order
                .iter()
                .copied()
                .filter(|p| !self.state.selected.contains(p)),
        );
        Ok(self.apply(order, self.state.selected.clone(), tf!("把所选 {} 页移到开头", n)))
    }

    pub fn move_selected_to_end(&mut self) -> std::result::Result<bool, String> {
        if self.state.selected.is_empty() {
            return Err(tr("请先选择要移动的页面").into());
        }
        let moving: Vec<usize> = self
            .state
            .order
            .iter()
            .copied()
            .filter(|p| self.state.selected.contains(p))
            .collect();
        let n = moving.len();
        if n == self.state.order.len() {
            return Ok(false);
        }
        let mut order: Vec<usize> = self
            .state
            .order
            .iter()
            .copied()
            .filter(|p| !self.state.selected.contains(p))
            .collect();
        order.extend(moving);
        Ok(self.apply(order, self.state.selected.clone(), tf!("把所选 {} 页移到末尾", n)))
    }

    /// 把选中的一段移动到“原顺序中的第 slot 个间隙”（0..=当前页数）。
    pub fn move_selected_to_slot(&mut self, slot: usize) -> std::result::Result<bool, String> {
        if self.state.selected.is_empty() {
            return Err(tr("请先选择要拖动的页面").into());
        }
        let moving: Vec<usize> = self
            .state
            .order
            .iter()
            .copied()
            .filter(|p| self.state.selected.contains(p))
            .collect();
        let label = tf!("拖动调整顺序（所选 {} 页）", moving.len());
        self.move_originals_to_slot(&moving, slot, label)
    }

    /// 拖一个未选中的页面：只移动该页，其他选择保持不变。
    pub fn move_single_to_slot(&mut self, original: usize, slot: usize) -> std::result::Result<bool, String> {
        if !self.state.order.contains(&original) {
            return Err(tr("要移动的页面已不在当前页序中").into());
        }
        self.move_originals_to_slot(&[original], slot, tr("拖动调整单页顺序").into())
    }

    fn move_originals_to_slot(
        &mut self,
        moving: &[usize],
        slot: usize,
        label: String,
    ) -> std::result::Result<bool, String> {
        if slot > self.state.order.len() {
            return Err(tr("落点超出了页面范围").into());
        }
        let moving_set: BTreeSet<usize> = moving.iter().copied().collect();
        if moving_set.len() != moving.len() {
            return Err(tr("移动列表中包含重复页").into());
        }
        if moving_set.is_empty() || moving.iter().any(|p| !self.state.order.contains(p)) {
            return Err(tr("要移动的页面已不在当前页序中").into());
        }
        let moving_in_order: Vec<usize> = self
            .state
            .order
            .iter()
            .copied()
            .filter(|p| moving_set.contains(p))
            .collect();
        let rest: Vec<usize> = self
            .state
            .order
            .iter()
            .copied()
            .filter(|p| !moving_set.contains(p))
            .collect();
        let insert_at = self.state.order[..slot]
            .iter()
            .filter(|p| !moving_set.contains(p))
            .count();
        let mut order = Vec::with_capacity(self.state.order.len());
        order.extend_from_slice(&rest[..insert_at]);
        order.extend(moving_in_order);
        order.extend_from_slice(&rest[insert_at..]);
        Ok(self.apply(order, self.state.selected.clone(), label))
    }

    pub fn reset(&mut self) -> bool {
        let original: Vec<usize> = (0..self.total).collect();
        let mut changed = false;
        if self.state.order != original {
            changed = self.apply(original, BTreeSet::new(), tr("还原到原始页序").into());
        } else if !self.state.selected.is_empty() {
            self.clear_selection();
        }
        changed
    }

    pub fn undo(&mut self) -> bool {
        if let Some(entry) = self.undo.pop() {
            let current = std::mem::replace(&mut self.state, entry.state);
            self.redo.push(HistoryEntry {
                state: current,
                label: entry.label,
            });
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(entry) = self.redo.pop() {
            let current = std::mem::replace(&mut self.state, entry.state);
            self.undo.push(HistoryEntry {
                state: current,
                label: entry.label,
            });
            true
        } else {
            false
        }
    }
}

fn parse_endpoint(ep: &str, total: usize, allow_empty_as_total: bool) -> std::result::Result<usize, String> {
    if ep.is_empty() {
        if allow_empty_as_total {
            return Ok(total);
        }
        return Err(tr("页码范围缺少起始页").into());
    }
    if let Some(rest) = ep.strip_prefix('-') {
        if rest.is_empty() {
            return Err(tr("页码不完整：单独的 '-' 不代表任何页").into());
        }
        let n: usize = rest
            .parse()
            .map_err(|_| tf!("页码不合法: {}", ep))?;
        if n == 0 || n > total {
            return Err(tf!("倒数第 {} 页超出范围（共 {} 页）", n, total));
        }
        return Ok(total - n + 1);
    }
    let p: usize = ep.parse().map_err(|_| tf!("页码不合法: {}", ep))?;
    if p == 0 || p > total {
        return Err(tf!("第 {} 页超出范围（共 {} 页）", p, total));
    }
    Ok(p)
}

/// 把 "1-3, 5, 8-, -1, -2--1" 解析成当前顺序的 0-based 位置（去重、升序）。
pub fn parse_page_range(expr: &str, total: usize) -> std::result::Result<Vec<usize>, String> {
    if total == 0 {
        return Err(tr("当前没有页面").into());
    }
    if expr.trim().is_empty() {
        return Err(tr("请输入页码范围，例如 1-3,5,8-").into());
    }
    let mut set = BTreeSet::new();
    for part in expr.split([',', '，']) {
        let compact: String = part.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.is_empty() {
            continue;
        }
        // 找当前条目的分隔 '-'：它前面紧邻数字（第一个负号是倒数页码的负号）。
        let sep = compact
            .char_indices()
            .skip(1)
            .find(|&(i, c)| c == '-' && compact[..i].chars().last().is_some_and(|p| p.is_ascii_digit()))
            .map(|(i, _)| i);
        match sep {
            Some(i) => {
                let a = &compact[..i];
                let b = &compact[i + 1..];
                let start = parse_endpoint(a, total, false)?;
                let end = parse_endpoint(b, total, true)?;
                if start > end {
                    return Err(tf!("区间起点 {} 大于终点 {}", start, end));
                }
                for p in start..=end {
                    set.insert(p - 1);
                }
            }
            None => {
                let p = parse_endpoint(&compact, total, false)?;
                set.insert(p - 1);
            }
        }
    }
    if set.is_empty() {
        return Err(tr("没有解析出任何页码").into());
    }
    Ok(set.into_iter().collect())
}

/// 按页面计划（原始页序号，0-based）生成新 PDF；同目录临时文件验证页数后才替换目标。
pub fn save_order(input: &Path, order: &[usize], out: &Path) -> Result<usize> {
    if order.is_empty() {
        bail!("{}", tr("页面计划为空，至少保留 1 页"));
    }
    let mut doc = crate::pdfops::load(input)?;
    let total = doc.get_pages().len();
    let mut seen = BTreeSet::new();
    for &o in order {
        if o >= total {
            bail!("{}", tf!("页面计划引用了不存在的原第 {} 页（共 {} 页）", o + 1, total));
        }
        if !seen.insert(o) {
            bail!("{}", tf!("页面计划包含重复页：原第 {} 页", o + 1));
        }
    }
    let pages: Vec<u32> = order.iter().map(|&o| (o + 1) as u32).collect();
    if let Ok(cat) = doc.catalog_mut() {
        cat.remove(b"Outlines");
        cat.remove(b"AcroForm");
    }
    crate::pdfops::set_page_order(&mut doc, &pages)?;
    let expected = order.len();
    crate::safeio::atomic_write(out, |tmp| {
        doc.save(tmp).map(|_| ()).map_err(anyhow::Error::from)?;
        let len = std::fs::metadata(tmp)?.len();
        if len == 0 {
            bail!("{}", tf!("输出文件为空: {}", tmp.display()));
        }
        let check = crate::pdfops::load(tmp)?;
        let n = check.get_pages().len();
        if n != expected {
            bail!("{}", tf!("输出页数 {} 与计划页数 {} 不一致", n, expected));
        }
        Ok(())
    })
    .with_context(|| tf!("写入 {} 失败", out.display()))?;
    Ok(expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(order_len: usize) -> PagePlan {
        let mut p = PagePlan::new(order_len);
        p.select_positions(&[0]);
        p
    }

    #[test]
    fn range_parser_supports_ranges_negatives_and_chinese_comma() {
        let _ = crate::i18n::set_lang(crate::i18n::Lang::ZhHans);
        assert_eq!(parse_page_range("1-3, 5, 8-", 8).unwrap(), vec![0, 1, 2, 4, 7]);
        assert_eq!(parse_page_range("8-", 10).unwrap(), vec![7, 8, 9]);
        assert_eq!(parse_page_range("-1", 5).unwrap(), vec![4]);
        assert_eq!(parse_page_range("-2--1", 5).unwrap(), vec![3, 4]);
        assert_eq!(parse_page_range("1，3-4", 5).unwrap(), vec![0, 2, 3]);
        assert_eq!(parse_page_range("3,1,2,2", 5).unwrap(), vec![0, 1, 2]);
        assert!(parse_page_range("1-9", 5).unwrap_err().contains("超出范围"));
        assert!(parse_page_range("5-3", 5).is_err());
        assert!(parse_page_range("", 5).is_err());
        assert!(parse_page_range("abc", 5).is_err());
        assert!(parse_page_range("-6", 5).is_err());
    }

    #[test]
    fn delete_keep_move_and_undo_redo() {
        let mut p = plan(5);
        p.select_positions(&[1, 3]);
        assert_eq!(p.selected(), &BTreeSet::from([1, 3]));
        p.delete_selected().unwrap();
        assert_eq!(p.order(), &[0, 2, 4]);
        assert!(p.selected().is_empty());
        assert!(p.undo());
        assert_eq!(p.order(), &[0, 1, 2, 3, 4]);
        assert_eq!(p.selected(), &BTreeSet::from([1, 3]));
        assert!(p.redo());
        assert_eq!(p.order(), &[0, 2, 4]);
        assert!(p.undo());

        p.select_positions(&[1, 3]);
        p.keep_only_selected().unwrap();
        assert_eq!(p.order(), &[1, 3]);
        assert!(p.selected().is_empty());
        p.clear_selection();
        assert!(p.undo());
        assert_eq!(p.order(), &[0, 1, 2, 3, 4]);

        p.select_positions(&[1, 3]);
        p.move_selected_to_end().unwrap();
        assert_eq!(p.order(), &[0, 2, 4, 1, 3]);
        assert_eq!(p.selected(), &BTreeSet::from([1, 3]));
        p.move_selected_to_start().unwrap();
        assert_eq!(p.order(), &[1, 3, 0, 2, 4]);
    }

    #[test]
    fn cannot_delete_all_pages_and_reset_restores_identity() {
        let _ = crate::i18n::set_lang(crate::i18n::Lang::ZhHans);
        let mut p = PagePlan::new(2);
        p.select_all();
        assert!(p.delete_selected().unwrap_err().contains("至少保留 1 页"));
        p.select_positions(&[0]);
        p.delete_selected().unwrap();
        assert!(p.is_modified());
        assert!(p.reset());
        assert_eq!(p.order(), &[0, 1]);
        assert!(!p.is_modified());
        assert!(p.can_undo(), "reset 也进入撤销栈，可以撤销");
        assert!(p.undo());
        assert_eq!(p.order(), &[1], "撤销 reset 应回到还原前的页序");
    }

    #[test]
    fn drag_selected_block_and_single_unselected_page() {
        let mut p = PagePlan::new(6);
        p.select_positions(&[1, 3]);
        // 把选中的 1、3 放到原顺序第 5 个间隙之前（即 5 号页前）。
        p.move_selected_to_slot(5).unwrap();
        assert_eq!(p.order(), &[0, 2, 4, 1, 3, 5]);
        assert_eq!(p.selected(), &BTreeSet::from([1, 3]));

        let mut p = PagePlan::new(4);
        p.select_positions(&[0]); // 保持选择，拖动未选中的 2
        p.move_single_to_slot(2, 0).unwrap();
        assert_eq!(p.order(), &[2, 0, 1, 3]);
        assert_eq!(p.selected(), &BTreeSet::from([0]));
        assert!(p.move_selected_to_slot(99).is_err());
    }

    #[test]
    fn selection_shortcuts_follow_current_order() {
        let mut p = PagePlan::new(5);
        p.select_positions(&[0, 2, 4]);
        p.invert_selection();
        assert_eq!(p.selected(), &BTreeSet::from([1, 3]));
        p.select_all();
        assert_eq!(p.selected().len(), 5);
        p.delete_selected().unwrap_err();
    }
}
