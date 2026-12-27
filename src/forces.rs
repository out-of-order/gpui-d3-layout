use std::collections::HashMap;

use gpui::Point;
use uuid::Uuid;

use crate::{quadtree::QuadTree, rng::Lcg, simulation::Graph};

pub trait Force {
    // modifies the node.velocity by applying said force to the node.
    // force contribution is multiplied by alpha.
    fn apply_force(&mut self, alpha: f32, nodes: &mut Graph);
}

// ----- Link Force ------
// Springs between linked nodes, equivalent to d3-force's `forceLink`. The
// rest length keeps `gap` between the two node borders so links never pull
// nodes into each other's collision radius.
pub struct LinkForce {
    pub gap: f32,
    // Number of links attached to each node, counted once on the first
    // application.
    degrees: HashMap<Uuid, usize>,
}

impl LinkForce {
    pub fn new() -> Self {
        Self {
            gap: 40.,
            degrees: HashMap::new(),
        }
    }

    fn count_degrees(adjacency_list: &HashMap<Uuid, Vec<Uuid>>) -> HashMap<Uuid, usize> {
        let mut degrees: HashMap<Uuid, usize> = HashMap::new();
        for (source, targets) in adjacency_list {
            *degrees.entry(*source).or_default() += targets.len();
            for target in targets {
                *degrees.entry(*target).or_default() += 1;
            }
        }
        degrees
    }
}

impl Default for LinkForce {
    fn default() -> Self {
        Self::new()
    }
}

impl Force for LinkForce {
    fn apply_force(&mut self, alpha: f32, graph: &mut Graph) {
        let Graph {
            nodes,
            adjacency_list,
        } = graph;
        if self.degrees.is_empty() {
            self.degrees = Self::count_degrees(adjacency_list);
        }
        for (source_id, targets) in adjacency_list.iter() {
            for target_id in targets {
                if source_id == target_id {
                    continue;
                }
                let (Some(source), Some(target)) = (nodes.get(source_id), nodes.get(target_id))
                else {
                    continue;
                };
                let offset = target.position + target.velocity - source.position - source.velocity;
                let length = (offset.x * offset.x + offset.y * offset.y).sqrt();
                if length == 0.0 {
                    continue;
                }
                let rest_length = source.radius + target.radius + self.gap;
                let source_degree = self.degrees.get(source_id).copied().unwrap_or(1).max(1) as f32;
                let target_degree = self.degrees.get(target_id).copied().unwrap_or(1).max(1) as f32;
                // A node shared by many links gets a softer spring from each
                // of them, so their pulls add up to one correction instead of
                // overshooting.
                let strength = 1.0 / source_degree.min(target_degree);
                let correction = offset * ((length - rest_length) / length * alpha * strength);
                // The end with fewer links moves more: a leaf moves to its
                // hub rather than dragging the hub around.
                let target_share = source_degree / (source_degree + target_degree);
                if let Some(target) = nodes.get_mut(target_id) {
                    target.velocity -= correction * target_share;
                }
                if let Some(source) = nodes.get_mut(source_id) {
                    source.velocity += correction * (1.0 - target_share);
                }
            }
        }
    }
}

// ----- Many-Body Force ------
// A Barnes-Hut approximated n-body force (repulsion by default, since
// `strength` defaults negative), equivalent to d3-force's `forceManyBody`.
pub struct ManyBodyForce {
    pub strength: f32,
    pub theta: f32,
    pub distance_min: f32,
    pub distance_max: f32,
    strengths: HashMap<Uuid, f32>,
    rng: Lcg,
}

impl ManyBodyForce {
    pub fn new() -> Self {
        Self {
            strength: -30.,
            theta: 0.9,
            distance_min: 1.,
            distance_max: f32::INFINITY,
            strengths: HashMap::new(),
            rng: Lcg::new(),
        }
    }

    fn init_strengths(&mut self, nodes: &Graph) {
        self.strengths = nodes.nodes.keys().map(|id| (*id, self.strength)).collect();
    }
}

impl Default for ManyBodyForce {
    fn default() -> Self {
        Self::new()
    }
}

impl Force for ManyBodyForce {
    fn apply_force(&mut self, alpha: f32, nodes: &mut Graph) {
        if nodes.nodes.len() < 2 {
            return;
        }
        self.init_strengths(nodes);

        let mut tree = QuadTree::new(nodes);
        tree.accumulate_charge(&self.strengths);

        let theta2 = self.theta * self.theta;
        let distance_min2 = self.distance_min * self.distance_min;
        let distance_max2 = self.distance_max * self.distance_max;

        let mut deltas: HashMap<Uuid, Point<f32>> = HashMap::with_capacity(nodes.nodes.len());
        for (id, node) in nodes.nodes.iter() {
            let delta = tree.apply_charge(
                *id,
                node.position,
                &self.strengths,
                theta2,
                distance_min2,
                distance_max2,
                &mut self.rng,
            );
            deltas.insert(*id, delta);
        }

        for (id, delta) in deltas {
            nodes.nodes.get_mut(&id).unwrap().velocity += delta * alpha;
        }
    }
}

// ----- Center Force ------
pub struct CenterForce {
    pub strength: f32,
}

impl CenterForce {
    pub fn new() -> Self {
        Self { strength: 0.01 }
    }
}

impl Default for CenterForce {
    fn default() -> Self {
        Self::new()
    }
}

impl Force for CenterForce {
    fn apply_force(&mut self, alpha: f32, nodes: &mut Graph) {
        for node in nodes.nodes.values_mut() {
            node.velocity -= node.position * (self.strength * alpha);
        }
    }
}

// ----- Collide Force ------
// Keeps nodes from overlapping by treating each one as a circle of
// `Node::radius` and pushing overlapping pairs apart, equivalent to
// d3-force's `forceCollide`. Note that, like d3's collide force, this is
// *not* scaled by `alpha`: collisions should keep resolving at full
// strength even as the simulation cools down.
pub struct CollideForce {
    pub strength: f32,
    pub iterations: usize,
    rng: Lcg,
}

impl CollideForce {
    pub fn new() -> Self {
        Self {
            strength: 1.,
            iterations: 1,
            rng: Lcg::new(),
        }
    }
}

impl Default for CollideForce {
    fn default() -> Self {
        Self::new()
    }
}

impl Force for CollideForce {
    fn apply_force(&mut self, _alpha: f32, nodes: &mut Graph) {
        if nodes.nodes.len() < 2 {
            return;
        }
        let radii: HashMap<Uuid, f32> = nodes
            .nodes
            .iter()
            .map(|(id, node)| (*id, node.radius.max(0.0)))
            .collect();

        for _ in 0..self.iterations.max(1) {
            let mut tree = QuadTree::new(nodes);
            tree.accumulate_radius(&radii);

            let mut deltas: HashMap<Uuid, Point<f32>> = HashMap::new();
            for (id, node) in nodes.nodes.iter() {
                let own_radius = radii.get(id).copied().unwrap_or(0.0);
                tree.apply_collisions(
                    *id,
                    node.position,
                    own_radius,
                    &radii,
                    self.strength,
                    &mut self.rng,
                    &mut deltas,
                );
            }

            for (id, delta) in deltas {
                nodes.nodes.get_mut(&id).unwrap().velocity += delta;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use gpui::{Point, SharedString};

    use crate::{
        forces::{CollideForce, Force, LinkForce, ManyBodyForce},
        simulation::{Graph, Node},
    };

    #[test]
    fn test_link_force_does_not_pull_a_hub_past_its_leaves() {
        let hub_id = uuid::Uuid::new_v4();
        let leaf_ids: Vec<uuid::Uuid> = (0..3).map(|_| uuid::Uuid::new_v4()).collect();
        let node = |x: f32| Node {
            position: Point { x, y: 0. },
            velocity: Point::default(),
            label: SharedString::default(),
            radius: 5.0,
        };
        let mut nodes = HashMap::from([(hub_id, node(0.))]);
        for leaf_id in &leaf_ids {
            nodes.insert(*leaf_id, node(300.));
        }
        let mut graph = Graph {
            adjacency_list: HashMap::from([(hub_id, leaf_ids.clone())]),
            nodes,
        };
        let mut force = LinkForce::new();
        force.gap = 0.0;
        force.apply_force(1., &mut graph);
        let stretch = 300. - 10.;
        let hub_velocity = graph.nodes[&hub_id].velocity.x;
        let leaf_velocity = -graph.nodes[&leaf_ids[0]].velocity.x;
        assert!(hub_velocity < stretch, "hub velocity {hub_velocity}");
        assert!(leaf_velocity > hub_velocity / 3.0);
    }

    #[test]
    fn test_link_force() {
        let (source_id, source_node) = (uuid::Uuid::new_v4(), Point { x: 0., y: 0. });
        let (target_id, target_node) = (uuid::Uuid::new_v4(), Point { x: 200., y: 0. });
        let mut force = LinkForce::new();
        force.gap = 110.;
        let adjacency_list =
            HashMap::from([(source_id, vec![target_id]), (target_id, vec![source_id])]);
        let nodes = HashMap::from([
            (
                source_id,
                Node {
                    position: source_node,
                    velocity: Point::default(),
                    label: SharedString::default(),
                    radius: 5.0,
                },
            ),
            (
                target_id,
                Node {
                    position: target_node,
                    velocity: Point::default(),
                    label: SharedString::default(),
                    radius: 5.0,
                },
            ),
        ]);
        let mut nodes: Graph = Graph {
            adjacency_list,
            nodes,
        };
        // Both nodes have two links (one in each direction), so each link has
        // strength 1/2 and its correction is split evenly. The first link
        // closes (200 - 120) / 2 = 40, moving each node by 20. The second one
        // sees the updated velocities, (160 - 120) / 2 = 20, moving each by 10.
        force.apply_force(1., &mut nodes);
        let source = nodes.nodes.get(&source_id).unwrap();
        assert_eq!(source.velocity, Point { x: 30., y: 0. });
        let target = nodes.nodes.get(&target_id).unwrap();
        assert_eq!(target.velocity, Point { x: -30., y: 0. });
    }

    #[test]
    fn test_many_body_force_repels_nodes_apart() {
        let (source_id, source_node) = (uuid::Uuid::new_v4(), Point { x: 0., y: 0. });
        let (target_id, target_node) = (uuid::Uuid::new_v4(), Point { x: 10., y: 0. });
        let nodes = HashMap::from([
            (
                source_id,
                Node {
                    position: source_node,
                    velocity: Point::default(),
                    label: SharedString::default(),
                    radius: 5.0,
                },
            ),
            (
                target_id,
                Node {
                    position: target_node,
                    velocity: Point::default(),
                    label: SharedString::default(),
                    radius: 5.0,
                },
            ),
        ]);
        let mut graph = Graph {
            adjacency_list: HashMap::new(),
            nodes,
        };
        let mut force = ManyBodyForce::default();
        force.apply_force(1., &mut graph);
        let source = graph.nodes.get(&source_id).unwrap();
        let target = graph.nodes.get(&target_id).unwrap();
        // default strength is negative (repulsion), so the two nodes should
        // be pushed apart, away from each other.
        assert!(source.velocity.x < 0.0);
        assert!(target.velocity.x > 0.0);
    }

    #[test]
    fn test_collide_force_pushes_overlapping_nodes_apart() {
        let (source_id, source_node) = (uuid::Uuid::new_v4(), Point { x: 0., y: 0. });
        let (target_id, target_node) = (uuid::Uuid::new_v4(), Point { x: 4., y: 0. });
        let nodes = HashMap::from([
            (
                source_id,
                Node {
                    position: source_node,
                    velocity: Point::default(),
                    label: SharedString::default(),
                    radius: 5.0,
                },
            ),
            (
                target_id,
                Node {
                    position: target_node,
                    velocity: Point::default(),
                    label: SharedString::default(),
                    radius: 5.0,
                },
            ),
        ]);
        let mut graph = Graph {
            adjacency_list: HashMap::new(),
            nodes,
        };
        let mut force = CollideForce::default();
        force.apply_force(1., &mut graph);
        let source = graph.nodes.get(&source_id).unwrap();
        let target = graph.nodes.get(&target_id).unwrap();
        // the two radius-5 circles are only 4 apart (overlapping), so they
        // should be pushed apart along the x axis, symmetrically.
        assert!(source.velocity.x < 0.0);
        assert!(target.velocity.x > 0.0);
        assert_eq!(source.velocity.x, -target.velocity.x);
    }

    #[test]
    fn test_collide_force_ignores_non_overlapping_nodes() {
        let (source_id, source_node) = (uuid::Uuid::new_v4(), Point { x: 0., y: 0. });
        let (target_id, target_node) = (uuid::Uuid::new_v4(), Point { x: 100., y: 0. });
        let nodes = HashMap::from([
            (
                source_id,
                Node {
                    position: source_node,
                    velocity: Point::default(),
                    label: SharedString::default(),
                    radius: 5.0,
                },
            ),
            (
                target_id,
                Node {
                    position: target_node,
                    velocity: Point::default(),
                    label: SharedString::default(),
                    radius: 5.0,
                },
            ),
        ]);
        let mut graph = Graph {
            adjacency_list: HashMap::new(),
            nodes,
        };
        let mut force = CollideForce::default();
        force.apply_force(1., &mut graph);
        let source = graph.nodes.get(&source_id).unwrap();
        let target = graph.nodes.get(&target_id).unwrap();
        assert_eq!(source.velocity, Point::default());
        assert_eq!(target.velocity, Point::default());
    }
}
