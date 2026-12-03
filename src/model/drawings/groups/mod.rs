//! The groups of a market's drawings: the tree read from what each drawing says it is in
//! ([`super::filing`]), and the changes made to it.
//!
//! A chart's list runs bottom first and a tree topmost first. A group is one block of the stack,
//! which [`normalize`] restores after any change: a drawing that stands apart from its group
//! (appended by another computer, say) joins the block where the group's lowest drawing is.
//!
//! Drawings merged from two computers can say different things of one group: its name, and which
//! group it is in. Each is settled on its own, the highest revision winning and a tie going to
//! the smallest value, so a rename on one computer and a move on another both stand. Nothing
//! about the stack or the drawings' ids is asked, so every computer holding the same drawings
//! reads the same groups. An edit marks what it changes as the newest ([`supersede`]); merging
//! only reads.
//! Pure.

use super::Drawing;
use super::filing::{Filing, GroupTag, MAX_GROUP_DEPTH, clean_name};
use serde::Deserialize;
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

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
    pub name_rev: u32,
    pub place_rev: u32,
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
    /// The ids of every drawing in the group that can be selected, however deep, topmost first.
    pub fn members(&self) -> Vec<u64> {
        let mut ids = Vec::new();
        collect_ids(&self.children, &mut ids);
        ids
    }
}

fn collect_ids(nodes: &[Node], ids: &mut Vec<u64>) {
    for node in nodes {
        match node {
            Node::Drawing(drawing) => {
                if drawing.tool().is_some() {
                    ids.push(drawing.stored_id());
                }
            }
            Node::Group(group) => collect_ids(&group.children, ids),
        }
    }
}

// MARK: Reading and writing the list

/// What counts for one group: the group it is in and its name, and how new each is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Claim {
    parent: Option<u64>,
    name: String,
    name_rev: u32,
    place_rev: u32,
}

/// Each group of a list and what counts for it, parents free of loops.
#[derive(Debug, Default)]
pub struct Claims(BTreeMap<u64, Claim>);

/// The tags a drawing carries. One this version cannot read still says where it is, so it stays
/// in its group; nothing is written back to it.
fn tags(drawing: &Drawing) -> Cow<'_, [GroupTag]> {
    match drawing {
        Drawing::Unreadable(raw) => Cow::Owned(
            raw.as_object()
                .and_then(|variants| variants.values().next())
                .and_then(|body| body.get("filing"))
                .and_then(|filing| Filing::deserialize(filing).ok())
                .map(|mut filing| {
                    filing.sanitize();
                    filing.groups
                })
                .unwrap_or_default(),
        ),
        _ => drawing
            .filing()
            .map_or(Cow::Borrowed(&[]), |filing| Cow::Borrowed(&filing.groups)),
    }
}

/// A path as it counts: a group named twice once, nothing past the limit.
fn path(tags: &[GroupTag]) -> impl Iterator<Item = &GroupTag> {
    let mut seen = HashSet::new();
    tags.iter()
        .filter(move |group| seen.insert(group.id))
        .take(MAX_GROUP_DEPTH)
}

/// The greatest wins: the newest, and of two as new the smaller value.
type Said<T> = (u32, Reverse<T>);

/// What `drawings` say of their groups, the winner of each ([module docs](self)).
pub fn claims<'a>(drawings: impl IntoIterator<Item = &'a Drawing>) -> Claims {
    let all: Vec<Cow<[GroupTag]>> = drawings.into_iter().map(tags).collect();
    let mut best: BTreeMap<u64, (Said<&str>, Said<Option<u64>>)> = BTreeMap::new();
    for tags in &all {
        let mut parent = None;
        for tag in path(tags) {
            let name = (tag.name_rev, Reverse(tag.name.as_str()));
            let place = (tag.place_rev, Reverse(parent));
            let kept = best.entry(tag.id).or_insert((name, place));
            kept.0 = name.max(kept.0);
            kept.1 = place.max(kept.1);
            parent = Some(tag.id);
        }
    }
    let mut claims: BTreeMap<u64, Claim> = best
        .into_iter()
        .map(|(id, ((name_rev, name), (place_rev, parent)))| {
            let claim = Claim {
                parent: parent.0,
                name: name.0.to_owned(),
                name_rev,
                place_rev,
            };
            (id, claim)
        })
        .collect();
    unloop(&mut claims);
    Claims(claims)
}

/// Two computers can put two groups inside each other. In every such loop the group with the
/// smallest id goes to the top of the tree.
fn unloop(claims: &mut BTreeMap<u64, Claim>) {
    let ids: Vec<u64> = claims.keys().copied().collect();
    let mut sound: HashSet<u64> = HashSet::new();
    for id in ids {
        let mut walked = vec![id];
        let mut seen: HashSet<u64> = [id].into();
        let mut next = claims[&id].parent;
        while let Some(parent) = next.filter(|parent| !sound.contains(parent)) {
            if !seen.insert(parent) {
                let from = walked.iter().position(|other| *other == parent);
                let smallest = from.and_then(|from| walked[from..].iter().min().copied());
                if let Some(claim) = smallest.and_then(|id| claims.get_mut(&id)) {
                    claim.parent = None;
                }
                break;
            }
            walked.push(parent);
            next = claims.get(&parent).and_then(|claim| claim.parent);
        }
        sound.extend(walked);
    }
}

impl Claims {
    /// The groups from the top of the tree down to `id`. Parents resolved one by one can add up to
    /// more than the limit; the groups past it are gone, their drawings in the last that fits.
    fn chain(&self, id: u64) -> Vec<u64> {
        let mut chain = Vec::new();
        let mut next = Some(id);
        while let Some(id) = next {
            chain.push(id);
            next = self.0.get(&id).and_then(|claim| claim.parent);
        }
        chain.reverse();
        chain.truncate(MAX_GROUP_DEPTH);
        chain
    }

    /// The path of the group `innermost`, as a drawing in it carries it.
    fn tags_to(&self, innermost: u64) -> Vec<GroupTag> {
        self.chain(innermost)
            .into_iter()
            .filter_map(|id| {
                self.0.get(&id).map(|claim| GroupTag {
                    id,
                    name: claim.name.clone(),
                    name_rev: claim.name_rev,
                    place_rev: claim.place_rev,
                })
            })
            .collect()
    }
}

/// What an edit starts from, to tell what it changed.
pub struct Before(Claims);

pub fn before(drawings: &[Drawing]) -> Before {
    Before(claims(drawings))
}

/// The revision of a value an edit left as `changed` says, over the two it was known by.
fn newer(was: u32, now: u32, changed: bool) -> u32 {
    was.max(now).saturating_add(u32::from(changed))
}

/// After an edit of `drawings`, marks every group name and place that is not what `was` said as
/// newer than both, so a computer that still holds the old one takes the edit. Only what this
/// version can write is read for it: a drawing it cannot keeps saying what it said, and loses to
/// this.
pub fn supersede(was: &Before, drawings: &mut [Drawing]) {
    let now = claims(drawings.iter().filter(|d| d.filing().is_some()));
    let revs: HashMap<u64, (u32, u32)> = now
        .0
        .iter()
        .filter_map(|(id, claim)| {
            let old = was.0.0.get(id)?;
            let name = newer(old.name_rev, claim.name_rev, old.name != claim.name);
            let place = newer(old.place_rev, claim.place_rev, old.parent != claim.parent);
            Some((*id, (name, place)))
        })
        .collect();
    for filing in drawings.iter_mut().filter_map(Drawing::filing_mut) {
        for tag in &mut filing.groups {
            if let Some((name, place)) = revs.get(&tag.id) {
                tag.name_rev = *name;
                tag.place_rev = *place;
            }
        }
    }
}

/// The drawing but for how it is filed.
fn shape_of(drawing: &Drawing) -> Drawing {
    let mut shape = drawing.clone();
    if let Some(filing) = shape.filing_mut() {
        *filing = Filing::default();
    }
    shape
}

fn innermost(filing: &Filing) -> Option<u64> {
    path(&filing.groups).last().map(|group| group.id)
}

/// Two versions of one drawing changed on two computers since they both held `base`: its shape
/// and look, its name and the group it is in each go with the side that changed them, and where
/// both did, with `winner`. What the groups are called and where they are is settled as between
/// any two drawings. A version this build cannot write is not merged into: `winner` stays.
pub fn merge_versions(base: Option<&Drawing>, winner: &Drawing, loser: &Drawing) -> Drawing {
    let (Some(first), Some(second)) = (winner.filing(), loser.filing()) else {
        return winner.clone();
    };
    let base_filing = base.and_then(Drawing::filing);
    // `winner` left a part as it was: whatever `loser` has of it is the only change.
    let name = match base_filing {
        Some(base) if base.name == first.name => second,
        _ => first,
    };
    let place = match base_filing {
        Some(base) if innermost(base) == innermost(first) => second,
        _ => first,
    };
    let shape = match base {
        Some(base) if shape_of(base) == shape_of(winner) => loser,
        _ => winner,
    };
    let mut merged = shape.clone();
    if let Some(filing) = merged.filing_mut() {
        let both = claims([winner, loser]);
        filing.name = name.name.clone();
        filing.groups = innermost(place).map_or_else(Vec::new, |id| both.tags_to(id));
    }
    merged
}

/// The tree of `drawings` (bottom first), topmost first. A group is where its lowest drawing is,
/// so one added on top of it elsewhere does not carry the whole group to the front. A drawing is
/// in the innermost group it names, wherever that group is by now.
pub fn build(drawings: &[Drawing]) -> Vec<Node> {
    let claims = claims(drawings);
    let mut roots = Vec::new();
    // Where each group seen so far is: the index at every level down to it.
    let mut places: HashMap<u64, Vec<usize>> = HashMap::new();
    for drawing in drawings {
        let tags = tags(drawing);
        let at = path(&tags).last().map_or_else(Vec::new, |innermost| {
            // A group met before has its place; only a new one's chain is walked.
            places.get(&innermost.id).cloned().unwrap_or_else(|| {
                let chain = claims.chain(innermost.id);
                ensure(&mut roots, &mut places, &claims, &chain)
            })
        });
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

/// The place of the innermost group of `chain`, making the groups that are not there yet.
fn ensure(
    roots: &mut Vec<Node>,
    places: &mut HashMap<u64, Vec<usize>>,
    claims: &Claims,
    chain: &[u64],
) -> Vec<usize> {
    let Some((id, parents)) = chain.split_last() else {
        return Vec::new();
    };
    if let Some(at) = places.get(id) {
        return at.clone();
    }
    let mut at = ensure(roots, places, claims, parents);
    let children = children_at(roots, &at);
    at.push(children.len());
    let claim = &claims.0[id];
    children.push(Node::Group(Group {
        id: *id,
        name: claim.name.clone(),
        name_rev: claim.name_rev,
        place_rev: claim.place_rev,
        children: Vec::new(),
    }));
    places.insert(*id, at.clone());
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
                    // [`create`] and [`move_to`] refuse to go past the limit, and [`build`] cuts
                    // what merged claims add up to.
                    let deeper = path.len() < MAX_GROUP_DEPTH;
                    if deeper {
                        path.push(GroupTag {
                            id: group.id,
                            name: group.name,
                            name_rev: group.name_rev,
                            place_rev: group.place_rev,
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
    drawings.iter().any(|d| !tags(d).is_empty())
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
    let claims = claims(drawings);
    let taken: HashSet<&str> = claims.0.values().map(|claim| claim.name.as_str()).collect();
    (1..)
        .map(name)
        .find(|candidate| !taken.contains(candidate.as_str()))
        .unwrap_or_default()
}

/// The groups the selection holds as groups: those the user picked as such (`picked`, while it
/// still is the selection `selected`) and those inside them.
pub fn picked_groups(drawings: &[Drawing], selected: &[u64], picked: &[Item]) -> HashSet<u64> {
    fn walk(
        nodes: &[Node],
        picked: &HashSet<Item>,
        taken: bool,
        groups: &mut HashSet<u64>,
        ids: &mut HashSet<u64>,
    ) {
        for node in nodes {
            let taken = taken || picked.contains(&node.item());
            match node {
                Node::Drawing(drawing) => {
                    if taken && drawing.tool().is_some() {
                        ids.insert(drawing.id());
                    }
                }
                Node::Group(group) => {
                    if taken {
                        groups.insert(group.id);
                    }
                    walk(&group.children, picked, taken, groups, ids);
                }
            }
        }
    }
    let (mut groups, mut ids) = (HashSet::new(), HashSet::new());
    if !picked.is_empty() {
        let picked = picked.iter().copied().collect();
        walk(&build(drawings), &picked, false, &mut groups, &mut ids);
        if ids != selected.iter().copied().collect() {
            groups.clear();
        }
    }
    groups
}

/// The drawings of `selected` as a copy carries them: with the groups the selection holds as
/// groups ([`picked_groups`]), with no group otherwise.
pub fn carried(drawings: &[Drawing], selected: &[u64], picked: &[Item]) -> Vec<Drawing> {
    let groups = picked_groups(drawings, selected, picked);
    drawings
        .iter()
        .filter(|drawing| selected.contains(&drawing.id()))
        .cloned()
        .map(|mut drawing| {
            if let Some(filing) = drawing.filing_mut() {
                filing.groups.retain(|group| groups.contains(&group.id));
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
        name_rev: 0,
        place_rev: 0,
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
