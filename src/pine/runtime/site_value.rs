//! A request's result kept apart from the chart's state, and copied out every time it is used.
//!
//! A collection or object an expression returns is a handle into the state it was made in. The
//! chart gets a copy of its own each time it is handed one, never the same handle twice: a result
//! the site remembers for the next bar, or for a second call in the same bar, would otherwise be
//! one array the script then changes (`array.push`) and reads back changed on a later bar.

use std::collections::HashMap;
use std::sync::Arc;

use super::arrays::Array;
use super::state::RuntimeState;
use super::value::{RefKind, RuntimeValue};

/// What a request returned: a value, with the collections and objects it holds kept in a heap of
/// the value's own (none for a number, a string or `na`).
#[derive(Clone, Debug)]
pub struct SiteValue {
    value: RuntimeValue,
    heap: Option<Arc<RuntimeState>>,
}

impl SiteValue {
    /// `na`.
    pub fn na() -> Self {
        Self {
            value: RuntimeValue::Na,
            heap: None,
        }
    }

    /// Keeps `value`, which was made in `source`: what it holds is copied into a heap of its own.
    pub fn capture(value: RuntimeValue, source: &RuntimeState) -> Self {
        if !holds_reference(&value) {
            return Self { value, heap: None };
        }
        let mut heap = RuntimeState::default();
        let value = ReferenceExport::new(source).export(value, &mut heap);
        Self {
            value,
            heap: Some(Arc::new(heap)),
        }
    }

    /// The value for the chart: what it holds is copied into `chart`, new handles every time.
    pub fn hand_out(&self, chart: &mut RuntimeState) -> RuntimeValue {
        match &self.heap {
            None => self.value.clone(),
            Some(heap) => ReferenceExport::new(heap).export(self.value.clone(), chart),
        }
    }
}

/// Whether `value` is, or in a tuple holds, a handle.
fn holds_reference(value: &RuntimeValue) -> bool {
    match value {
        RuntimeValue::Ref(..) => true,
        RuntimeValue::Tuple(items) => items.iter().any(holds_reference),
        _ => false,
    }
}

/// Copies the collections and objects a security expression returned out of the site's own state
/// and into the chart's. Each supported handle is registered before copying its contents so aliases
/// and cycles survive. Unsupported handles, such as drawings, become `na`.
pub(super) struct ReferenceExport<'a> {
    source: &'a RuntimeState,
    copies: HashMap<(RefKind, usize), usize>,
}

impl<'a> ReferenceExport<'a> {
    pub(super) fn new(source: &'a RuntimeState) -> Self {
        Self {
            source,
            copies: HashMap::new(),
        }
    }

    pub(super) fn export(
        &mut self,
        value: RuntimeValue,
        target: &mut RuntimeState,
    ) -> RuntimeValue {
        match value {
            RuntimeValue::Tuple(mut items) => {
                self.export_values(&mut items, target);
                RuntimeValue::Tuple(items)
            }
            RuntimeValue::Ref(kind, id) => self.copy(kind, id, target),
            other => other,
        }
    }

    fn export_values<'value>(
        &mut self,
        values: impl IntoIterator<Item = &'value mut RuntimeValue>,
        target: &mut RuntimeState,
    ) {
        for value in values {
            *value = self.export(std::mem::replace(value, RuntimeValue::Na), target);
        }
    }

    fn copy(&mut self, kind: RefKind, id: usize, target: &mut RuntimeState) -> RuntimeValue {
        if kind == RefKind::Array {
            self.copy_parents(id, target);
        }
        if let Some(&handle) = self.copies.get(&(kind, id)) {
            return RuntimeValue::Ref(kind, handle);
        }
        let handle = match kind {
            RefKind::Array => {
                let Some(mut array) = self.source.arrays.get(&id).cloned() else {
                    return RuntimeValue::Na;
                };
                let handle = self.register(kind, id, target);
                match &mut array {
                    Array::Own(items) => self.export_values(items, target),
                    // A window goes with its parent, and still looks at it where it lands.
                    Array::Window(window) => {
                        let RuntimeValue::Ref(_, parent) =
                            self.copy(RefKind::Array, window.parent, target)
                        else {
                            return RuntimeValue::Na;
                        };
                        window.parent = parent;
                    }
                }
                target.arrays.insert(handle, array);
                handle
            }
            RefKind::Object => {
                let Some(mut object) = self.source.instances.get(&id).cloned() else {
                    return RuntimeValue::Na;
                };
                let handle = self.register(kind, id, target);
                self.export_values(object.fields.values_mut(), target);
                target.instances.insert(handle, object);
                handle
            }
            RefKind::Map => {
                let Some(mut map) = self.source.maps.get(&id).cloned() else {
                    return RuntimeValue::Na;
                };
                let handle = self.register(kind, id, target);
                self.export_values(map.values_mut(), target);
                target.maps.insert(handle, map);
                handle
            }
            RefKind::Matrix => {
                let Some(mut matrix) = self.source.matrices.get(&id).cloned() else {
                    return RuntimeValue::Na;
                };
                let handle = self.register(kind, id, target);
                self.export_values(matrix.all_elements_mut(), target);
                target.matrices.insert(handle, matrix);
                handle
            }
            _ => return RuntimeValue::Na,
        };
        RuntimeValue::Ref(kind, handle)
    }

    /// Copies the arrays a slice looks through, outermost first, so a long chain of slices is not
    /// one call deep for each.
    fn copy_parents(&mut self, id: usize, target: &mut RuntimeState) {
        let mut parents = Vec::new();
        let mut next = id;
        while let Some(Array::Window(window)) = self.source.arrays.get(&next) {
            if self.copies.contains_key(&(RefKind::Array, window.parent)) {
                break;
            }
            next = window.parent;
            parents.push(next);
        }
        for parent in parents.into_iter().rev() {
            self.copy(RefKind::Array, parent, target);
        }
    }

    fn register(&mut self, kind: RefKind, id: usize, target: &mut RuntimeState) -> usize {
        target.next_reference += 1;
        let handle = target.next_reference;
        self.copies.insert((kind, id), handle);
        handle
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pine::runtime::arrays::Window;
    use crate::pine::runtime::containers::{Map, Matrix, Object};

    fn state_with_array(items: Vec<RuntimeValue>) -> (RuntimeState, RuntimeValue) {
        let mut state = RuntimeState::default();
        state.next_reference += 1;
        let id = state.next_reference;
        state.arrays.insert(id, Array::Own(items));
        (state, RuntimeValue::Ref(RefKind::Array, id))
    }

    fn items(state: &RuntimeState, value: &RuntimeValue) -> Vec<RuntimeValue> {
        let RuntimeValue::Ref(RefKind::Array, id) = value else {
            panic!("{value:?}");
        };
        state.arrays[id].own().to_vec()
    }

    #[test]
    fn a_scalar_is_kept_without_a_heap() {
        let source = RuntimeState::default();
        for value in [
            RuntimeValue::Na,
            RuntimeValue::Int(3),
            RuntimeValue::Bool(true),
        ] {
            let kept = SiteValue::capture(value.clone(), &source);
            assert!(kept.heap.is_none());
            assert_eq!(kept.hand_out(&mut RuntimeState::default()), value);
        }
        assert!(!holds_reference(&RuntimeValue::Tuple(vec![
            RuntimeValue::Int(1)
        ])));
    }

    #[test]
    fn every_hand_out_is_a_copy_of_its_own() {
        let (source, array) = state_with_array(vec![RuntimeValue::Int(7)]);
        let kept = SiteValue::capture(array, &source);
        let mut chart = RuntimeState::default();
        let first = kept.hand_out(&mut chart);
        let second = kept.hand_out(&mut chart);
        assert_ne!(first, second, "a new handle each time");
        let RuntimeValue::Ref(RefKind::Array, id) = &first else {
            panic!("{first:?}");
        };
        chart
            .arrays
            .insert_at(*id, 1, [RuntimeValue::Int(8)])
            .unwrap();
        assert_eq!(items(&chart, &first).len(), 2);
        assert_eq!(items(&chart, &second), vec![RuntimeValue::Int(7)]);
        let third = kept.hand_out(&mut chart);
        assert_eq!(items(&chart, &third), vec![RuntimeValue::Int(7)]);
    }

    #[test]
    fn what_the_source_does_later_does_not_reach_a_captured_value() {
        let (mut source, array) = state_with_array(vec![RuntimeValue::Int(1)]);
        let kept = SiteValue::capture(array.clone(), &source);
        let RuntimeValue::Ref(_, id) = &array else {
            unreachable!()
        };
        source
            .arrays
            .insert_at(*id, 1, [RuntimeValue::Int(2)])
            .unwrap();
        let mut chart = RuntimeState::default();
        let value = kept.hand_out(&mut chart);
        assert_eq!(items(&chart, &value), vec![RuntimeValue::Int(1)]);
    }

    /// A slice goes with its array and still looks at the copy of it, also when both are handed
    /// out together.
    #[test]
    fn a_slice_is_captured_with_the_array_it_looks_at() {
        let (mut source, array) = state_with_array(vec![RuntimeValue::Int(1)]);
        let RuntimeValue::Ref(_, parent) = array else {
            unreachable!()
        };
        source.next_reference += 1;
        let slice = source.next_reference;
        let window = Window {
            parent,
            from: 0,
            len: 1,
        };
        source.arrays.insert(slice, Array::Window(window));
        let tuple = RuntimeValue::Tuple(vec![RuntimeValue::Ref(RefKind::Array, slice), array]);
        let kept = SiteValue::capture(tuple, &source);
        let mut chart = RuntimeState::default();
        let RuntimeValue::Tuple(handed) = kept.hand_out(&mut chart) else {
            panic!("a tuple");
        };
        let [RuntimeValue::Ref(_, slice), RuntimeValue::Ref(_, parent)] = handed[..] else {
            panic!("{handed:?}");
        };
        chart.arrays.items_mut(slice).expect("slice")[0] = RuntimeValue::Int(9);
        assert_eq!(
            chart.arrays.items(parent),
            Some(&[RuntimeValue::Int(9)][..])
        );
    }

    #[test]
    fn a_long_chain_of_slices_is_captured_without_recursing_along_it() {
        let (mut source, array) = state_with_array(vec![RuntimeValue::Int(3)]);
        let RuntimeValue::Ref(_, mut parent) = array else {
            unreachable!()
        };
        for _ in 0..100_000 {
            source.next_reference += 1;
            let window = Window {
                parent,
                from: 0,
                len: 1,
            };
            parent = source.next_reference;
            source.arrays.insert(parent, Array::Window(window));
        }
        let kept = SiteValue::capture(RuntimeValue::Ref(RefKind::Array, parent), &source);
        let mut chart = RuntimeState::default();
        let RuntimeValue::Ref(_, handed) = kept.hand_out(&mut chart) else {
            panic!("an array");
        };
        assert_eq!(
            chart.arrays.items(handed),
            Some(&[RuntimeValue::Int(3)][..])
        );
    }

    #[test]
    fn a_tuple_of_arrays_is_captured_whole() {
        let (source, array) = state_with_array(vec![RuntimeValue::Int(5)]);
        let tuple = RuntimeValue::Tuple(vec![array.clone(), RuntimeValue::Int(9), array]);
        assert!(holds_reference(&tuple));
        let kept = SiteValue::capture(tuple, &source);
        let mut chart = RuntimeState::default();
        let RuntimeValue::Tuple(parts) = kept.hand_out(&mut chart) else {
            panic!("a tuple");
        };
        assert_eq!(parts[1], RuntimeValue::Int(9));
        assert_eq!(parts[0], parts[2], "an array reached twice is copied once");
        assert_eq!(items(&chart, &parts[0]), vec![RuntimeValue::Int(5)]);
    }

    #[test]
    fn reference_export_copies_arrays_across_the_boundary() {
        let mut source = RuntimeState::default();
        source.next_reference += 1;
        source
            .arrays
            .insert(1, Array::Own(vec![RuntimeValue::Int(5)]));
        let mut exporter = ReferenceExport::new(&source);

        let mut target = RuntimeState::default();
        let value = exporter.export(RuntimeValue::Ref(RefKind::Array, 1), &mut target);
        let RuntimeValue::Ref(RefKind::Array, handle) = value else {
            panic!("{value:?}");
        };
        assert_eq!(target.arrays[&handle].own(), [RuntimeValue::Int(5)]);
    }

    #[test]
    fn reference_export_follows_nested_handles_and_degrades_drawings() {
        let mut source = RuntimeState::default();
        source.next_reference += 1;
        let array_id = source.next_reference;
        source
            .arrays
            .insert(array_id, Array::Own(vec![RuntimeValue::Int(7)]));
        source.next_reference += 1;
        let object_id = source.next_reference;
        source.instances.insert(
            object_id,
            crate::pine::runtime::containers::Object {
                type_name: "T".to_owned(),
                fields: [
                    (
                        "arr".to_owned(),
                        RuntimeValue::Ref(RefKind::Array, array_id),
                    ),
                    ("line".to_owned(), RuntimeValue::Ref(RefKind::Line, 99)),
                ]
                .into_iter()
                .collect(),
            },
        );
        // A self-referential array (a cycle), to check handles reached twice copy once.
        source.next_reference += 1;
        let cycle_id = source.next_reference;
        source.arrays.insert(
            cycle_id,
            Array::Own(vec![RuntimeValue::Ref(RefKind::Array, cycle_id)]),
        );

        let mut exporter = ReferenceExport::new(&source);
        let mut target = RuntimeState::default();

        let value = exporter.export(RuntimeValue::Ref(RefKind::Object, object_id), &mut target);
        let RuntimeValue::Ref(RefKind::Object, handle) = value else {
            panic!("{value:?}");
        };
        let object = &target.instances[&handle];
        let RuntimeValue::Ref(RefKind::Array, arr_handle) = &object.fields["arr"] else {
            panic!();
        };
        assert_eq!(target.arrays[arr_handle].own(), [RuntimeValue::Int(7)]);
        assert_eq!(
            object.fields["line"],
            RuntimeValue::Na,
            "a drawing handle is na"
        );

        let cycle = exporter.export(RuntimeValue::Ref(RefKind::Array, cycle_id), &mut target);
        let RuntimeValue::Ref(RefKind::Array, cycle_handle) = cycle else {
            panic!("{cycle:?}");
        };
        assert_eq!(
            target.arrays[&cycle_handle].own(),
            [RuntimeValue::Ref(RefKind::Array, cycle_handle)],
            "a cycle survives the copy"
        );
    }

    #[test]
    fn reference_export_remaps_maps_and_matrices_in_the_same_graph() {
        let mut source = RuntimeState::default();
        let mut target = RuntimeState::default();
        let sample = |price, grid| Object {
            type_name: "Sample".to_owned(),
            fields: HashMap::from([
                ("price".to_owned(), RuntimeValue::Float(price)),
                ("grid".to_owned(), grid),
            ]),
        };
        target.instances.insert(1, sample(1.0, RuntimeValue::Na));
        target.next_reference = 1;
        source
            .instances
            .insert(1, sample(123.0, RuntimeValue::Ref(RefKind::Matrix, 2)));
        let sample_ref = RuntimeValue::Ref(RefKind::Object, 1);
        source.matrices.insert(
            2,
            Matrix::from_elements(
                2,
                1,
                vec![sample_ref.clone(), RuntimeValue::Ref(RefKind::Footprint, 1)],
            ),
        );
        let mut map = Map::default();
        map.insert(&RuntimeValue::Int(2), sample_ref.clone())
            .unwrap();
        map.insert(&RuntimeValue::Int(1), sample_ref).unwrap();
        source.maps.insert(3, map);
        source.next_reference = 3;

        let value =
            ReferenceExport::new(&source).export(RuntimeValue::Ref(RefKind::Map, 3), &mut target);
        let RuntimeValue::Ref(RefKind::Map, map_id) = value else {
            panic!("{value:?}");
        };
        let map = &target.maps[&map_id];
        assert_eq!(map.keys(), vec![RuntimeValue::Int(2), RuntimeValue::Int(1)]);
        let values = map.values();
        let RuntimeValue::Ref(RefKind::Object, sample_id) = values[0] else {
            panic!("{values:?}");
        };
        assert_eq!(values[0], values[1]);
        let fields = &target.instances[&sample_id].fields;
        assert_eq!(fields["price"], RuntimeValue::Float(123.0));
        assert_eq!(
            target.instances[&1].fields["price"],
            RuntimeValue::Float(1.0)
        );
        let RuntimeValue::Ref(RefKind::Matrix, matrix_id) = fields["grid"] else {
            panic!("{fields:?}");
        };
        assert_eq!(
            target.matrices[&matrix_id],
            Matrix::from_elements(
                2,
                1,
                vec![
                    RuntimeValue::Ref(RefKind::Object, sample_id),
                    RuntimeValue::Na
                ],
            )
        );
    }
}
