//! The groups of a market's drawings: the tree read from what each drawing says it is in
//! ([`super::filing`]), and the changes made to it.
//!
//! A chart's list runs bottom first and a tree topmost first. A group is one block of the stack,
//! which [`normalize`] restores after any change: a drawing that stands apart from its group
//! (appended by another computer, say) joins the block where the group's lowest drawing is.
//! Pure.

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

/// The tree of `drawings` (bottom first), topmost first. A group is where its lowest drawing is,
/// so one added on top of it elsewhere does not carry the whole group to the front. Drawings that
/// disagree about a group's name (two computers' edits merged) follow the topmost.
pub fn build(drawings: &[Drawing]) -> Vec<Node> {
    let mut roots = Vec::new();
    // Where each group seen so far is: the index at every level down to it.
    let mut places: HashMap<u64, Vec<usize>> = HashMap::new();
    for drawing in drawings {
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
    topmost_first(&mut roots);
    roots
}

/// Turns a tree built bottom first the other way up.
fn topmost_first(nodes: &mut [Node]) {
    nodes.reverse();
    for node in nodes {
        if let Node::Group(group) = node {
            topmost_first(&mut group.children);
        }
    }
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
    if let Some(at) = places.get(&tag.id).cloned() {
        // A higher drawing says what the group is called.
        let (index, up) = at.split_last().expect("a group has a place");
        if let Node::Group(group) = &mut children_at(roots, up)[*index] {
            group.name.clone_from(&tag.name);
        }
        ensure(roots, places, parents);
        return at;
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
                    // [`create`] and [`move_to`] refuse to go past the limit. Only filings that
                    // disagree about where a group is can still add up to more; the groups past it
                    // join the one above.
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

/// How many groups one inside another `nodes` hold.
fn height(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            Node::Drawing(_) => 0,
            Node::Group(group) => 1 + height(&group.children),
        })
        .max()
        .unwrap_or(0)
}

/// How many groups something directly in `parent` is in.
fn depth_in(nodes: &[Node], parent: Option<u64>) -> usize {
    parent.map_or(0, |id| {
        locate(nodes, Item::Group(id), None).map_or(0, |(up, _)| 1 + depth_in(nodes, up))
    })
}

/// Puts `items` into a new group, which takes the place of the topmost of them. `None` when none
/// of them is there, or the groups would nest past [`MAX_GROUP_DEPTH`].
pub fn create(drawings: &[Drawing], items: &[Item], id: u64, name: &str) -> Option<Vec<Drawing>> {
    let items: HashSet<Item> = items.iter().copied().collect();
    let mut tree = build(drawings);
    // The topmost chosen item that no other chosen item holds.
    let first = first_of(&tree, &items)?;
    let (parent, index) = locate(&tree, first, None)?;
    let mut taken = Vec::new();
    take(&mut tree, &items, &mut taken);
    let new = vec![Node::Group(Group {
        id,
        name: clean_name(name),
        children: taken,
    })];
    if depth_in(&tree, parent) + height(&new) > MAX_GROUP_DEPTH {
        return None;
    }
    insert(&mut tree, parent, index, new);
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
/// one of the items or inside one, something named is gone, or the groups would nest past
/// [`MAX_GROUP_DEPTH`].
pub fn move_to(drawings: &[Drawing], items: &[Item], place: Place) -> Option<Vec<Drawing>> {
    let items: HashSet<Item> = items.iter().copied().collect();
    let mut tree = build(drawings);
    let mut taken = Vec::new();
    take(&mut tree, &items, &mut taken);
    if taken.is_empty() {
        return None;
    }
    let (parent, index) = match place {
        Place::Bottom => (None, tree.len()),
        Place::Into(id) => {
            group(&tree, id)?;
            (Some(id), 0)
        }
        Place::Above(target) => locate(&tree, target, None)?,
        Place::Below(target) => {
            locate(&tree, target, None).map(|(parent, index)| (parent, index + 1))?
        }
    };
    if depth_in(&tree, parent) + height(&taken) > MAX_GROUP_DEPTH {
        return None;
    }
    insert(&mut tree, parent, index, taken);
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

/// Moves the drawings `ids` among their neighbours: positive steps bring them forward. A group
/// selected whole moves as one block, a group beside them is one step, and nothing leaves the
/// group it is in. What moves together keeps its order. Returns whether anything moved.
pub fn restack(drawings: &mut Vec<Drawing>, ids: &[u64], step: i32) -> bool {
    let items: HashSet<Item> = match ids {
        // One drawing is itself, even the only one of its group.
        [id] => [Item::Drawing(*id)].into(),
        _ => items_of(drawings, ids).into_iter().collect(),
    };
    let mut tree = build(drawings);
    if !restack_nodes(&mut tree, &items, step) {
        return false;
    }
    *drawings = flatten(tree);
    true
}

fn restack_nodes(nodes: &mut [Node], items: &HashSet<Item>, step: i32) -> bool {
    let mut moved = false;
    // The tree runs topmost first: forward is towards index 0.
    for _ in 0..step.unsigned_abs().min(nodes.len() as u32) {
        let picked = |node: &Node| items.contains(&node.item());
        if step > 0 {
            for index in 1..nodes.len() {
                if picked(&nodes[index]) && !picked(&nodes[index - 1]) {
                    nodes.swap(index, index - 1);
                    moved = true;
                }
            }
        } else {
            for index in (0..nodes.len().saturating_sub(1)).rev() {
                if picked(&nodes[index]) && !picked(&nodes[index + 1]) {
                    nodes.swap(index, index + 1);
                    moved = true;
                }
            }
        }
    }
    for node in nodes {
        if let Node::Group(group) = node
            && !items.contains(&Item::Group(group.id))
        {
            moved |= restack_nodes(&mut group.children, items, step);
        }
    }
    moved
}

#[cfg(test)]
mod tests;
