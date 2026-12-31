//! Steps that give a group more or less room. They start from the sizes that a
//! Screen has when they are carried out, so each one builds on the last.
use super::{invalid, Axis, Client, LayoutNode, NodeId, ScreenModel};
use std::io;

/// No step makes a group smaller than this share of its split.
const LEAST_SHARE: f64 = 0.05;

#[derive(Clone, Debug, PartialEq)]
pub enum SizeChange {
    /// The group gets this share of the nearest split around it along the
    /// axis, or gives it up where that is negative.
    Group {
        slot: String,
        axis: Axis,
        share: f64,
    },
    /// All parts of each split get the same room.
    Equal,
}

impl SizeChange {
    /// The splits under `root` that change, with their next sizes. None where
    /// nothing is beside the group.
    pub fn of(&self, root: &LayoutNode) -> Option<Vec<(String, Vec<f64>)>> {
        let mut changed = Vec::new();
        let mut change = |id: &str, sizes: &[f64], next: Vec<f64>| {
            let mut pairs = sizes.iter().zip(&next);
            if pairs.any(|(size, next)| (size - next).abs() > 1e-9) {
                changed.push((id.to_owned(), next));
            }
        };
        match self {
            SizeChange::Group { slot, axis, share } => {
                let slot = NodeId::from(slot.as_str());
                let (id, index, sizes) = split_around(root, &slot, axis)?;
                if let Some(next) = grown(sizes, index, *share) {
                    change(id, sizes, next);
                }
            }
            SizeChange::Equal => {
                for (id, sizes) in splits(root) {
                    // Beside a group put aside, the sizes in sight are not the whole.
                    let each = sizes.iter().sum::<f64>() / sizes.len().max(1) as f64;
                    change(id, sizes, vec![each; sizes.len()]);
                }
            }
        }
        Some(changed)
    }
}

/// The innermost split along `axis` around the group, with the place of the
/// part that holds it.
fn split_around<'a>(
    node: &'a LayoutNode,
    slot: &NodeId,
    axis: &Axis,
) -> Option<(&'a str, usize, &'a [f64])> {
    let LayoutNode::Split {
        id,
        axis: its,
        children,
        sizes,
    } = node
    else {
        return None;
    };
    let mut parts = children.iter();
    let index = parts.position(|child| child.find_node(slot).is_some())?;
    split_around(&children[index], slot, axis)
        .or_else(|| (its == axis).then_some((id.as_str(), index, sizes)))
}

/// Every split under `root` with its sizes.
fn splits(root: &LayoutNode) -> Vec<(&str, &[f64])> {
    let mut found = Vec::new();
    let mut nodes = vec![root];
    while let Some(node) = nodes.pop() {
        if let LayoutNode::Split {
            id,
            children,
            sizes,
            ..
        } = node
        {
            found.push((id.as_str(), sizes.as_slice()));
            nodes.extend(children);
        }
    }
    found
}

/// The sizes once the one at `index` has grown by `share` of the whole, or
/// shrunk. The others give in proportion to what they can spare, and take in
/// proportion to what they have.
fn grown(sizes: &[f64], index: usize, share: f64) -> Option<Vec<f64>> {
    let its = *sizes.get(index)?;
    let length: f64 = sizes.iter().sum();
    let least = LEAST_SHARE * length;
    let spare = |size: f64| (size - least).max(0.);
    let others = sizes.iter().enumerate().filter(|(at, _)| *at != index);
    let others = others.map(|(_, size)| *size);
    let weight = |size: f64| if share > 0. { spare(size) } else { size };
    let total: f64 = others.map(weight).sum();
    let moved = (share * length).clamp(-spare(its), if share > 0. { total } else { 0. });
    if !total.is_finite() || total <= 0. {
        return None;
    }
    let next = |(at, size): (usize, &f64)| match at == index {
        true => its + moved,
        false => size - moved * weight(*size) / total,
    };
    Some(sizes.iter().enumerate().map(next).collect())
}

impl ScreenModel {
    pub fn change_sizes(&mut self, client: &Client, change: &SizeChange) -> io::Result<()> {
        let root = self.presentation_root();
        let root = root.ok_or_else(|| invalid("no layout is in view"))?;
        for (split, sizes) in change.of(root).unwrap_or_default() {
            self.resize_split(client, &split, sizes)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_grows_at_the_cost_of_all_others_beside_it() {
        let near = |sizes: Option<Vec<f64>>, expected: &[f64]| {
            let sizes = sizes.unwrap();
            let same = |(a, b): (&f64, &f64)| (a - b).abs() < 1e-9;
            assert!(sizes.iter().zip(expected).all(same), "{sizes:?}");
        };
        near(grown(&[0.4, 0.3, 0.3], 0, 0.1), &[0.5, 0.25, 0.25]);
        near(grown(&[0.5, 0.25, 0.25], 0, -0.1), &[0.4, 0.3, 0.3]);
        // One that has little left gives nothing, and there is an end.
        near(grown(&[0.6, 0.05, 0.35], 0, 0.1), &[0.7, 0.05, 0.25]);
        near(grown(&[0.88, 0.05, 0.07], 0, 0.1), &[0.9, 0.05, 0.05]);
        near(grown(&[0.1, 0.9], 0, -0.1), &[0.05, 0.95]);
        // Beside a group put aside, the sizes in sight are not the whole.
        near(grown(&[0.2, 0.2], 1, 0.1), &[0.16, 0.24]);
        assert_eq!(grown(&[1.], 0, 0.1), None);
        assert_eq!(grown(&[0.5, 0.5], 2, 0.1), None);
    }

    #[test]
    fn a_change_takes_the_nearest_split_or_all_of_them() {
        let slot = |id: &str| serde_json::json!({"type":"slot","id":id,"paneIds":[]});
        let root: LayoutNode = serde_json::from_value(serde_json::json!({
            "type":"split","id":"outer","axis":"horizontal","sizes":[0.5,0.5],"children":[
                {"type":"split","id":"inner","axis":"vertical","sizes":[0.2,0.8],"children":[
                    slot("a"), slot("b")]},
                slot("c")]
        }))
        .unwrap();
        let change = |slot: &str, axis: Axis| {
            let slot = slot.to_owned();
            let change = SizeChange::Group {
                slot,
                axis,
                share: 0.1,
            };
            change.of(&root).map(|changed| {
                let first = |(id, sizes): (String, Vec<f64>)| (id, (sizes[0] * 100.).round());
                changed.into_iter().map(first).collect::<Vec<_>>()
            })
        };
        let is = |id: &str, first: f64| Some(vec![(id.to_owned(), first)]);
        assert_eq!(change("a", Axis::Vertical), is("inner", 30.));
        assert_eq!(change("b", Axis::Vertical), is("inner", 10.));
        assert_eq!(change("b", Axis::Horizontal), is("outer", 60.));
        assert_eq!(change("c", Axis::Horizontal), is("outer", 40.));
        assert_eq!(change("c", Axis::Vertical), None);
        assert_eq!(change("gone", Axis::Vertical), None);
        // Only what is not equal yet.
        let equal = SizeChange::Equal.of(&root).unwrap();
        assert_eq!(equal, [("inner".to_owned(), vec![0.5, 0.5])]);
    }
}
