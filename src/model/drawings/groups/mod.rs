//! The groups of a market's drawings: the tree read from what each drawing says it is in
//! ([`super::filing`]), and the changes made to it.
//!
//! A chart's list runs bottom first and a tree topmost first. A group is one block of the stack:
//! it stands where its topmost drawing is and its members follow one another, which
//! [`normalize`] restores after any change. Pure.

use super::Drawing;
use super::filing::{GroupTag, MAX_GROUP_DEPTH, clean_name};
use std::collections::{HashMap, HashSet};

/// One entry of the tree, or of a group.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Drawing(Box<Drawing>),
    Group(Group),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub id: u64,
    pub name: String,
    /// Topmost first.
    pub children: Vec<Node>,
}

/// A drawing (by the id it is stored with) or a group.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Item {
    Drawing(u64),
    Group(u64),
}

/// Where moved items land.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Place {
    /// Just above (in front of) an item, in the group that item is in.
    Above(Item),
    /// Just below (behind) an item, in the group that item is in.
    Below(Item),
    /// At the top of a group.
    Into(u64),
    /// Behind everything, in no group.
    Bottom,
}

impl Node {
    pub fn item(&self) -> Item {
        match self {
            Self::Drawing(drawing) => Item::Drawing(drawing.stored_id()),
            Self::Group(group) => Item::Group(group.id),
        }
    }
}

impl Group {
    /// The ids of every drawing in the group, however deep, topmost first.
    pub fn members(&self) -> Vec<u64> {
        let mut ids = Vec::new();
        collect_ids(&self.children, &mut ids);
        ids
    }
}

fn collect_ids(nodes: &[Node], ids: &mut Vec<u64>) {
    for node in nodes {
        match node {
            Node::Drawing(drawing) => ids.push(drawing.stored_id()),
            Node::Group(group) => collect_ids(&group.children, ids),
        }
    }
}

// MARK: Reading and writing the list

/// The tree of `drawings` (bottom first), topmost first. A group is where its topmost drawing
/// is; drawings that disagree about where a group sits (two computers' edits merged) follow the
/// topmost.
pub fn build(drawings: &[Drawing]) -> Vec<Node> {
    let mut roots = Vec::new();
    // Where each group seen so far is: the index at every level down to it.
    let mut places: HashMap<u64, Vec<usize>> = HashMap::new();
    for drawing in drawings.iter().rev() {
        let mut seen = HashSet::new();
        let path: Vec<&GroupTag> = drawing
            .filing()
            .map(|filing| {
                filing
                    .groups
                    .iter()
                    .filter(|group| seen.insert(group.id))
                    .take(MAX_GROUP_DEPTH)
                    .collect()
            })
            .unwrap_or_default();
        let at = ensure(&mut roots, &mut places, &path);
        children_at(&mut roots, &at).push(Node::Drawing(Box::new(drawing.clone())));
    }
    roots
}

/// The place of the innermost group of `path`, making the groups that are not there yet.
fn ensure(
    roots: &mut Vec<Node>,
    places: &mut HashMap<u64, Vec<usize>>,
    path: &[&GroupTag],
) -> Vec<usize> {
    let Some((tag, parents)) = path.split_last() else {
        return Vec::new();
    };
    if let Some(at) = places.get(&tag.id) {
        return at.clone();
    }
    let mut at = ensure(roots, places, parents);
    let children = children_at(roots, &at);
    at.push(children.len());
    children.push(Node::Group(Group {
        id: tag.id,
        name: tag.name.clone(),
        children: Vec::new(),
    }));
    places.insert(tag.id, at.clone());
    at
}

fn children_at<'a>(mut nodes: &'a mut Vec<Node>, at: &[usize]) -> &'a mut Vec<Node> {
    for index in at {
        let Node::Group(group) = &mut nodes[*index] else {
            unreachable!("a place is made of groups");
        };
        nodes = &mut group.children;
    }
    nodes
}

/// The list of a tree, bottom first, every drawing saying the groups it is in now. A group with
/// nothing in it leaves no trace.
pub fn flatten(nodes: Vec<Node>) -> Vec<Drawing> {
    fn walk(nodes: Vec<Node>, path: &mut Vec<GroupTag>, out: &mut Vec<Drawing>) {
        for node in nodes {
            match node {
                Node::Drawing(mut drawing) => {
                    if let Some(filing) = drawing.filing_mut() {
                        filing.groups.clone_from(path);
                    }
                    out.push(*drawing);
                }
                Node::Group(group) => {
                    // Past the limit a group's drawings join the one above it.
                    let deeper = path.len() < MAX_GROUP_DEPTH;
                    if deeper {
                        path.push(GroupTag {
                            id: group.id,
                            name: group.name,
                        });
                    }
                    walk(group.children, path, out);
                    if deeper {
                        path.pop();
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(nodes, &mut Vec::new(), &mut out);
    out.reverse();
    out
}

fn grouped(drawings: &[Drawing]) -> bool {
    drawings
        .iter()
        .any(|d| d.filing().is_some_and(|filing| !filing.groups.is_empty()))
}

/// Makes every group one block of the stack, named and placed alike by all its drawings.
pub fn normalize(drawings: &mut Vec<Drawing>) {
    if grouped(drawings) {
        *drawings = flatten(build(drawings));
    }
}

// MARK: Looking

fn find(nodes: &[Node], item: Item) -> Option<&Node> {
    nodes.iter().find_map(|node| {
        if node.item() == item {
            return Some(node);
        }
        match node {
            Node::Group(group) => find(&group.children, item),
            Node::Drawing(_) => None,
        }
    })
}

/// The group `id` of the tree.
pub fn group(nodes: &[Node], id: u64) -> Option<&Group> {
    match find(nodes, Item::Group(id))? {
        Node::Group(group) => Some(group),
        Node::Drawing(_) => None,
    }
}

/// What a selection of drawings stands for: each group whose every drawing is selected as one
/// item, the other selected drawings as themselves, topmost first.
pub fn items_of(drawings: &[Drawing], selected: &[u64]) -> Vec<Item> {
    fn walk(nodes: &[Node], selected: &HashSet<u64>, out: &mut Vec<Item>) {
        for node in nodes {
            match node {
                Node::Drawing(drawing) => {
                    if selected.contains(&drawing.stored_id()) {
                        out.push(node.item());
                    }
                }
                Node::Group(group) => {
                    if group.members().iter().all(|id| selected.contains(id)) {
                        out.push(node.item());
                    } else {
                        walk(&group.children, selected, out);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(
        &build(drawings),
        &selected.iter().copied().collect(),
        &mut out,
    );
    out
}

/// The first "Group N" no group of `drawings` is called, `name` writing it.
pub fn free_name(drawings: &[Drawing], name: impl Fn(usize) -> String) -> String {
    let taken: HashSet<&str> = drawings
        .iter()
        .filter_map(Drawing::filing)
        .flat_map(|filing| filing.groups.iter().map(|group| group.name.as_str()))
        .collect();
    (1..)
        .map(name)
        .find(|candidate| !taken.contains(candidate.as_str()))
        .unwrap_or_default()
}

/// The drawings of `selected` as a copy carries them: with the groups the selection holds whole,
/// without those it holds part of.
pub fn carried(drawings: &[Drawing], selected: &[u64]) -> Vec<Drawing> {
    let selected: HashSet<u64> = selected.iter().copied().collect();
    let mut partial: HashSet<u64> = HashSet::new();
    for drawing in drawings {
        if !selected.contains(&drawing.id())
            && let Some(filing) = drawing.filing()
        {
            partial.extend(filing.groups.iter().map(|group| group.id));
        }
    }
    drawings
        .iter()
        .filter(|drawing| selected.contains(&drawing.id()))
        .cloned()
        .map(|mut drawing| {
            if let Some(filing) = drawing.filing_mut() {
                filing.groups.retain(|group| !partial.contains(&group.id));
            }
            drawing
        })
        .collect()
}

// MARK: Changing

/// Takes the nodes `items` name out of the tree, topmost first. A node inside a group that is
/// itself taken goes with it.
fn take(nodes: &mut Vec<Node>, items: &HashSet<Item>, taken: &mut Vec<Node>) {
    let mut index = 0;
    while index < nodes.len() {
        if items.contains(&nodes[index].item()) {
            taken.push(nodes.remove(index));
            continue;
        }
        if let Node::Group(group) = &mut nodes[index] {
            take(&mut group.children, items, taken);
        }
        index += 1;
    }
}

/// The group `item` is directly in (`None` for the top of the tree) and its index there.
fn locate(nodes: &[Node], item: Item, parent: Option<u64>) -> Option<(Option<u64>, usize)> {
    nodes.iter().enumerate().find_map(|(index, node)| {
        if node.item() == item {
            return Some((parent, index));
        }
        match node {
            Node::Group(group) => locate(&group.children, item, Some(group.id)),
            Node::Drawing(_) => None,
        }
    })
}

fn children_of(nodes: &mut Vec<Node>, parent: Option<u64>) -> Option<&mut Vec<Node>> {
    let Some(id) = parent else {
        return Some(nodes);
    };
    let (up, index) = locate(nodes, Item::Group(id), None)?;
    match children_of(nodes, up)?.get_mut(index)? {
        Node::Group(group) => Some(&mut group.children),
        Node::Drawing(_) => None,
    }
}

fn insert(nodes: &mut Vec<Node>, parent: Option<u64>, index: usize, moved: Vec<Node>) {
    if let Some(children) = children_of(nodes, parent) {
        let index = index.min(children.len());
        children.splice(index..index, moved);
    }
}

/// Puts `items` into a new group, which takes the place of the topmost of them. `None` when none
/// of them is there.
pub fn create(drawings: &[Drawing], items: &[Item], id: u64, name: &str) -> Option<Vec<Drawing>> {
    let items: HashSet<Item> = items.iter().copied().collect();
    let mut tree = build(drawings);
    // The topmost chosen item that no other chosen item holds.
    let first = first_of(&tree, &items)?;
    let (parent, index) = locate(&tree, first, None)?;
    let mut taken = Vec::new();
    take(&mut tree, &items, &mut taken);
    let new = Node::Group(Group {
        id,
        name: clean_name(name),
        children: taken,
    });
    insert(&mut tree, parent, index, vec![new]);
    Some(flatten(tree))
}

fn first_of(nodes: &[Node], items: &HashSet<Item>) -> Option<Item> {
    nodes.iter().find_map(|node| {
        if items.contains(&node.item()) {
            return Some(node.item());
        }
        match node {
            Node::Group(group) => first_of(&group.children, items),
            Node::Drawing(_) => None,
        }
    })
}

/// Moves `items`, in the order they stand, to `place`. `None` when that cannot be: the place is
/// one of the items or inside one, or something named is gone.
pub fn move_to(drawings: &[Drawing], items: &[Item], place: Place) -> Option<Vec<Drawing>> {
    let items: HashSet<Item> = items.iter().copied().collect();
    let mut tree = build(drawings);
    let mut taken = Vec::new();
    take(&mut tree, &items, &mut taken);
    if taken.is_empty() {
        return None;
    }
    match place {
        Place::Bottom => {
            tree.extend(taken);
        }
        Place::Into(id) => {
            group(&tree, id)?;
            insert(&mut tree, Some(id), 0, taken);
        }
        Place::Above(target) | Place::Below(target) => {
            let (parent, index) = locate(&tree, target, None)?;
            let after = usize::from(matches!(place, Place::Below(_)));
            insert(&mut tree, parent, index + after, taken);
        }
    }
    Some(flatten(tree))
}

/// Renames group `id`; an empty name leaves the old one.
pub fn rename(drawings: &[Drawing], id: u64, name: &str) -> Vec<Drawing> {
    let name = clean_name(name);
    let mut out = drawings.to_vec();
    if name.is_empty() {
        return out;
    }
    for filing in out.iter_mut().filter_map(Drawing::filing_mut) {
        for tag in filing.groups.iter_mut().filter(|tag| tag.id == id) {
            tag.name.clone_from(&name);
        }
    }
    out
}

/// Moves drawing `id` among its neighbours: positive steps bring it forward. A group beside it
/// is one step, and a drawing stays in the group it is in. Returns whether it moved.
pub fn reorder(drawings: &mut Vec<Drawing>, id: u64, step: i32) -> bool {
    let mut tree = build(drawings);
    let Some((parent, index)) = locate(&tree, Item::Drawing(id), None) else {
        return false;
    };
    let Some(children) = children_of(&mut tree, parent) else {
        return false;
    };
    // The tree runs topmost first, so forward is towards the front of the list.
    let last = children.len() as i64 - 1;
    let target = (index as i64 - i64::from(step)).clamp(0, last) as usize;
    if target == index {
        return false;
    }
    let node = children.remove(index);
    children.insert(target, node);
    *drawings = flatten(tree);
    true
}

#[cfg(test)]
mod tests;
