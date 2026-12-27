use std::{
    collections::{HashMap, HashSet, VecDeque},
    f32::consts::PI,
};

use gpui::{Bounds, Point, SharedString, Size};
use uuid::Uuid;

use crate::forces::Force;

#[derive(Clone, Debug)]
pub struct SimulationOptions {
    // decay options
    pub velocity_decay: f32,
    pub alpha_target: f32,
    pub alpha_decay: f32,
    pub alpha_min: f32,

    // Spacing of the phyllotaxis spiral used for position seeding. The
    // effective spacing is never smaller than the mean node radius, so wide
    // labels start roughly as dense as they end up.
    pub initial_radius: f32,
}

pub struct Simulation {
    pub options: SimulationOptions,
    pub graph: Graph,
    pub should_stop: bool,
    pub alpha: f32,
    pub forces: Vec<Box<dyn Force>>,
}

#[derive(Debug)]
pub struct Graph {
    pub nodes: HashMap<Uuid, Node>,
    pub adjacency_list: HashMap<Uuid, Vec<Uuid>>,
}

#[derive(Debug)]
pub struct Node {
    pub position: Point<f32>,
    pub velocity: Point<f32>,
    pub label: SharedString,
    // Collision radius used by `forces::CollideForce`. Callers that render
    // labels (e.g. `oden-app`) should derive this from the rendered title
    // size so wider titles keep more space around them.
    pub radius: f32,
}

impl Default for SimulationOptions {
    fn default() -> Self {
        // default values are taken from the d3-force repository
        Self {
            velocity_decay: 0.4,
            alpha_target: 0.0,
            alpha_decay: 0.0228,
            alpha_min: 0.001,
            initial_radius: 10.0,
        }
    }
}

impl Simulation {
    pub fn new(graph: Graph) -> Self {
        Self::with_options(graph, SimulationOptions::default())
    }

    /// Creates a simulation of `graph` that decays and seeds positions according to `options`.
    pub fn with_options(graph: Graph, options: SimulationOptions) -> Self {
        let mut simulation = Self {
            options,
            graph,
            should_stop: false,
            alpha: 1.0,
            forces: Vec::new(),
        };
        simulation.initialize_nodes();
        simulation
    }

    pub fn with_force(mut self, force: Box<dyn Force>) -> Self {
        self.forces.push(force);
        self
    }

    // Seeds the nodes on a phyllotaxis (sunflower) spiral, as d3-force does,
    // so the initial disc is uniformly filled instead of leaving the center
    // empty. Consecutive spiral points are far apart, so the points are
    // walked ring by ring around the center instead, and handed out in
    // breadth-first order over the links: linked nodes start side by side
    // instead of being pulled across the whole disc on the first tick.
    pub fn initialize_nodes(&mut self) {
        let node_count = self.graph.nodes.len();
        if node_count == 0 {
            return;
        }
        let mean_radius = self
            .graph
            .nodes
            .values()
            .map(|node| node.radius)
            .sum::<f32>()
            / node_count as f32;
        let spacing = self.options.initial_radius.max(mean_radius);
        let golden_angle = PI * (3.0 - 5.0_f32.sqrt());
        let ring_width = 2.0 * spacing;
        let mut slots: Vec<(usize, f32, Point<f32>)> = (0..node_count)
            .map(|index| {
                let radius = spacing * (0.5 + index as f32).sqrt();
                let angle = (index as f32 * golden_angle).rem_euclid(2.0 * PI);
                let ring = (radius / ring_width) as usize;
                let position = Point {
                    x: radius * angle.cos(),
                    y: radius * angle.sin(),
                };
                (ring, angle, position)
            })
            .collect();
        slots.sort_by(|first, second| first.0.cmp(&second.0).then(first.1.total_cmp(&second.1)));
        for (id, (_, _, position)) in self.breadth_first_order().iter().zip(slots) {
            if let Some(node) = self.graph.nodes.get_mut(id) {
                node.position = position;
            }
        }
    }

    // Node ids grouped by connected component, each component in
    // breadth-first order. Ids are sorted at every step to keep layouts
    // reproducible.
    fn breadth_first_order(&self) -> Vec<Uuid> {
        let mut neighbors: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for (source, targets) in &self.graph.adjacency_list {
            for target in targets {
                neighbors.entry(*source).or_default().push(*target);
                neighbors.entry(*target).or_default().push(*source);
            }
        }
        for ids in neighbors.values_mut() {
            ids.sort_unstable();
        }
        let mut ids: Vec<Uuid> = self.graph.nodes.keys().copied().collect();
        ids.sort_unstable();
        let mut visited: HashSet<Uuid> = HashSet::with_capacity(ids.len());
        let mut order = Vec::with_capacity(ids.len());
        let mut queue = VecDeque::new();
        for root in ids {
            if !visited.insert(root) {
                continue;
            }
            queue.push_back(root);
            while let Some(id) = queue.pop_front() {
                if self.graph.nodes.contains_key(&id) {
                    order.push(id);
                }
                for neighbor in neighbors.get(&id).into_iter().flatten() {
                    if visited.insert(*neighbor) {
                        queue.push_back(*neighbor);
                    }
                }
            }
        }
        order
    }

    // Smallest box containing every node together with its collision radius.
    pub fn bounds(&self) -> Option<Bounds<f32>> {
        let mut nodes = self.graph.nodes.values();
        let first = nodes.next()?;
        let (mut min, mut max) = (first.position, first.position);
        for node in self.graph.nodes.values() {
            min.x = min.x.min(node.position.x - node.radius);
            min.y = min.y.min(node.position.y - node.radius);
            max.x = max.x.max(node.position.x + node.radius);
            max.y = max.y.max(node.position.y + node.radius);
        }
        Some(Bounds {
            origin: min,
            size: Size {
                width: max.x - min.x,
                height: max.y - min.y,
            },
        })
    }

    pub fn tick(&mut self) {
        self.alpha += (self.options.alpha_target - self.alpha) * self.options.alpha_decay;
        if self.alpha <= self.options.alpha_min {
            self.should_stop = true;
            return;
        }
        for force in &mut self.forces {
            // apply the registered forces to the nodes.
            // forces will influence the velocity of the nodes.
            force.apply_force(self.alpha, &mut self.graph);
        }
        for node in self.graph.nodes.values_mut() {
            node.velocity *= 1.0 - self.options.velocity_decay;
            node.position += node.velocity;
        }
    }

    pub fn stop(&mut self) {
        self.should_stop = true;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use gpui::{Point, SharedString};
    use uuid::Uuid;

    use crate::simulation::{Graph, Node, Simulation};

    // instantiates a Graph object with `size` nodes.
    // all nodes are disconnected, for now.
    fn construct_graph(size: usize) -> Graph {
        let mut nodes = HashMap::new();
        for _ in 0..size {
            nodes.insert(
                Uuid::new_v4(),
                Node {
                    position: Point::default(),
                    velocity: Point::default(),
                    label: SharedString::default(),
                    radius: 5.0,
                },
            );
        }
        Graph {
            nodes,
            adjacency_list: HashMap::new(),
        }
    }

    #[test]
    fn test_alpha_should_decay_after_tick() {
        let graph = construct_graph(1);
        let mut simulation = Simulation::new(graph);
        let alpha_before = simulation.alpha;
        simulation.tick();
        let alpha_after = simulation.alpha;
        assert!(alpha_before > alpha_after);
    }

    #[test]
    fn test_seeding_fills_the_center_without_overlaps() {
        let simulation = Simulation::new(construct_graph(200));
        let positions: Vec<Point<f32>> = simulation
            .graph
            .nodes
            .values()
            .map(|node| node.position)
            .collect();
        let max_radius = positions
            .iter()
            .map(|position| (position.x * position.x + position.y * position.y).sqrt())
            .fold(0.0_f32, f32::max);
        let inner_count = positions
            .iter()
            .filter(|position| {
                (position.x * position.x + position.y * position.y).sqrt() < max_radius / 2.0
            })
            .count();
        // A uniformly filled disc holds a quarter of its nodes in the inner half radius.
        assert!(
            (40..=60).contains(&inner_count),
            "inner nodes: {inner_count}"
        );
        for (index, first) in positions.iter().enumerate() {
            for second in &positions[index + 1..] {
                let distance = ((first.x - second.x).powi(2) + (first.y - second.y).powi(2)).sqrt();
                assert!(distance > 1.0);
            }
        }
    }

    #[test]
    fn test_seeding_places_linked_nodes_side_by_side() {
        let mut graph = construct_graph(200);
        let mut ids: Vec<Uuid> = graph.nodes.keys().copied().collect();
        ids.sort_unstable();
        // The hub and its leaves are spread over the id order.
        let hub = ids[0];
        let leaves: Vec<Uuid> = ids.iter().copied().skip(40).step_by(40).collect();
        graph.adjacency_list.insert(hub, leaves.clone());
        let simulation = Simulation::new(graph);
        let spacing = simulation.options.initial_radius;
        let hub_position = simulation.graph.nodes[&hub].position;
        for leaf in &leaves {
            let offset = simulation.graph.nodes[leaf].position - hub_position;
            let distance = (offset.x * offset.x + offset.y * offset.y).sqrt();
            assert!(distance < 8.0 * spacing, "leaf seeded {distance} away");
        }
    }

    #[test]
    fn test_should_stop_after_thousand_ticks() {
        let graph = construct_graph(1);
        let mut simulation = Simulation::new(graph);
        for _ in 0..1000 {
            simulation.tick();
        }
        assert!(simulation.should_stop)
    }
}
