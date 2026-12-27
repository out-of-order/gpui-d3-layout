use gpui::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Render, SharedString,
    Styled, Window, WindowBounds, WindowOptions, div, px, rgb, size,
};
use gpui_d3_graph::{ForceGraph, GraphStyle, Labeled};
use uuid::Uuid;

struct Topic(SharedString);

impl Labeled for Topic {
    fn label(&self) -> SharedString {
        self.0.clone()
    }
}

struct Example {
    graph: Entity<ForceGraph>,
}

impl Render for Example {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0x1e1e2e))
            .child(self.graph.clone())
    }
}

fn build_graph(cx: &mut Context<ForceGraph>) -> ForceGraph {
    let clusters: [(&str, &[&str]); 8] = [
        (
            "Rust",
            &[
                "Ownership",
                "Borrowing",
                "Traits",
                "Lifetimes",
                "Cargo",
                "Macros",
                "Async",
            ],
        ),
        (
            "gpui",
            &["Element", "Entity", "Canvas", "Window", "Context", "Render"],
        ),
        (
            "d3-force",
            &["Link", "Many-body", "Center", "Collide", "Quadtree"],
        ),
        (
            "Databases",
            &["SQLite", "Indexes", "Transactions", "Migrations"],
        ),
        (
            "Editors",
            &["Vim", "Markdown", "Preview", "Shortcuts", "Themes"],
        ),
        ("Networking", &["TCP", "HTTP", "TLS", "DNS"]),
        ("Testing", &["Unit", "Integration", "Fixtures"]),
        ("Git", &["Branches", "Rebase", "Worktrees"]),
    ];
    let orphans = [
        "Inbox",
        "Ideas",
        "Reading list",
        "Groceries",
        "Travel",
        "Journal",
        "Recipes",
        "Quotes",
        "Music",
        "Garden",
        "Budget",
        "Workouts",
    ];
    let mut nodes = Vec::new();
    let mut links = Vec::new();
    for (topic, children) in clusters {
        let hub = Uuid::new_v4();
        nodes.push((hub, Topic(topic.into())));
        let mut targets = Vec::new();
        for child in children {
            let id = Uuid::new_v4();
            nodes.push((id, Topic((*child).into())));
            targets.push(id);
        }
        links.push((hub, targets));
    }
    for project in 1..=30 {
        let hub = Uuid::new_v4();
        nodes.push((hub, Topic(format!("Project {project}").into())));
        let mut targets = Vec::new();
        for task in 1..=3 + project % 6 {
            let id = Uuid::new_v4();
            nodes.push((id, Topic(format!("Task {project}.{task}").into())));
            targets.push(id);
        }
        links.push((hub, targets));
    }
    for draft in 1..=40 {
        nodes.push((Uuid::new_v4(), Topic(format!("Draft {draft}").into())));
    }
    for orphan in orphans {
        nodes.push((Uuid::new_v4(), Topic(orphan.into())));
    }

    let mut graph = ForceGraph::new(GraphStyle {
        vertex_color: rgb(0x89b4fa).into(),
        edge_color: rgb(0x585b70).into(),
        label_color: rgb(0xcdd6f4).into(),
        font_family: "Helvetica".into(),
    });
    graph.set_data(nodes, links, cx);
    graph
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.on_window_closed(|cx, _window_id| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(800.0), px(600.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        let window = cx.open_window(options, |_window, cx| {
            let graph = cx.new(build_graph);
            cx.new(|_cx| Example { graph })
        });
        if let Err(error) = window {
            eprintln!("failed to open the window: {error}");
            cx.quit();
        }
        cx.activate(true);
    });
}
