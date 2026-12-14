// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Rendering when the surfaces of every layer would not fit in the memory
//! budget. A whole frame is put together one step at a time, each layer
//! drawn just before it is needed and let go after, as 2.2.13 did. For
//! editing, what is below the edited layer is put together ahead of time,
//! and what is above it is kept layer by layer, so the edit shows the bytes
//! of a full render; the document's layers stay as they are.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use ugu_core::document::{Document, LayerId, LayerKind};
use ugu_core::filter::Kernel;
use vello_cpu::Pixmap;

use crate::composite::{Kept, Put, Stream};
use crate::document::{DocumentRenderer, scaled_size};
use crate::plan::{Composite, RenderPlan, SourceKind, Step};
use crate::tile::{Coverage, Pixel, TiledSurface};

/// A step's pixels kept by the editing split.
#[derive(Clone)]
pub enum Held {
    Tiles(Arc<TiledSurface>),
    Whole(Arc<Pixmap>),
}

impl From<Kept> for Held {
    fn from(kept: Kept) -> Self {
        match kept {
            Kept::Tiles(surface) => Self::Tiles(Arc::new(surface)),
            Kept::Whole(pixmap) => Self::Whole(Arc::new(pixmap)),
        }
    }
}

/// The plan as a tree of what is shown.
enum Node {
    Paint(LayerId, Composite),
    Group(Composite, Option<(LayerId, bool)>, Vec<Node>),
    Filter(Arc<Kernel>, Composite, Option<(LayerId, bool)>),
}

impl Node {
    fn through(&self) -> bool {
        matches!(self,Self::Group(composite,_,_) if composite.blend==ugu_core::ops::Blend::Through)
    }

    fn composite(&self) -> Composite {
        match self {
            Self::Paint(_, composite)
            | Self::Group(composite, _, _)
            | Self::Filter(_, composite, _) => *composite,
        }
    }

    /// Whether clipped nodes after it are cut to it.
    fn is_base(&self) -> bool {
        !self.composite().clipped && !matches!(self, Self::Filter(..))
    }

    /// How it is put together over the surface below: its source by
    /// `composite`, or the filter itself.
    fn put(&self) -> Put {
        match self {
            Self::Filter(kernel, composite, None) => Put::Filter(kernel.clone(), *composite),
            Self::Filter(kernel, composite, Some((_, inverted))) => {
                Put::MaskedFilter(kernel.clone(), *composite, *inverted)
            }
            _ => Put::Over(self.composite()),
        }
    }
}

fn tree(steps: &[Step]) -> Vec<Node> {
    type Level = (Option<(LayerId, bool)>, Vec<Node>);
    let mut levels: Vec<Level> = vec![(None, Vec::new())];
    for step in steps {
        match step {
            Step::Begin(_) | Step::BeginThrough(_) => levels.push((None, Vec::new())),
            Step::EndThrough(id, inverted) => {
                let (_, children) = levels.pop().expect("a group was begun");
                let (_, parent) = levels.last_mut().expect("the document level");
                parent.push(Node::Group(
                    Composite {
                        blend: ugu_core::ops::Blend::Through,
                        ..Composite::PLAIN
                    },
                    inverted.map(|value| (*id, value)),
                    children,
                ));
            }
            Step::Mask(id, inverted) => {
                levels.last_mut().expect("inside a group").0 = Some((*id, *inverted));
            }
            Step::End(_, composite) => {
                let (mask, children) = levels.pop().expect("a group was begun");
                let (_, parent) = levels.last_mut().expect("the document level");
                parent.push(Node::Group(*composite, mask, children));
            }
            Step::Paint(id, composite) => levels
                .last_mut()
                .expect("the document level")
                .1
                .push(Node::Paint(*id, *composite)),
            Step::Filter(_, composite, filter) => levels
                .last_mut()
                .expect("the document level")
                .1
                .push(Node::Filter(filter.kernel.clone(), *composite, filter.mask)),
        }
    }
    levels.pop().expect("the document level").1
}

/// The child indices to an editable paint or mask source.
fn path_to(nodes: &[Node], target: SourceKind) -> Option<Vec<usize>> {
    nodes
        .iter()
        .enumerate()
        .find_map(|(index, node)| match node {
            Node::Paint(id, _) => (target == SourceKind::Layer(*id)).then(|| vec![index]),
            Node::Group(_, Some((id, _)), _) | Node::Filter(_, _, Some((id, _)))
                if target == SourceKind::Mask(*id) =>
            {
                Some(vec![index])
            }
            Node::Group(_, _, children) => path_to(children, target).map(|mut rest| {
                rest.insert(0, index);
                rest
            }),
            Node::Filter(..) => None,
        })
}

/// A program with its sources, and which source is the edited layer.
pub struct Program {
    pub puts: Vec<Put>,
    pub sources: Vec<Held>,
    pub edited: Option<usize>,
    /// Where each paint layer drawn on the way shows anything, as its
    /// surface is let go.
    pub coverage: HashMap<SourceKind, Coverage>,
}

/// What the renderer needs to run nodes one step at a time.
struct Run<'a> {
    document: &'a Document,
    frame: Option<u32>,
    shrink: u32,
    /// Takes note of what each paint layer drawn covers.
    coverage: Option<&'a RefCell<HashMap<SourceKind, Coverage>>>,
}

impl DocumentRenderer {
    /// Draws `frame` of `plan` one step at a time; `false` when stopped.
    pub(crate) fn render_streamed(
        &mut self,
        document: &Document,
        plan: &RenderPlan,
        frame: u32,
        shrink: u32,
        pixmap: &mut Pixmap,
    ) -> bool {
        let run = Run {
            document,
            frame: plan.stroke_frame(frame),
            shrink,
            coverage: None,
        };
        let background = plan.background(document);
        match self.stream(&run, &tree(&plan.steps), Some(background)) {
            Some(done) => {
                *pixmap = done;
                true
            }
            None => false,
        }
    }

    /// A program for editing `layer` that keeps a few surfaces put together
    /// ahead of time; `None` when stopped.
    pub(crate) fn reduced(
        &mut self,
        document: &Document,
        plan: &RenderPlan,
        frame: u32,
        target: SourceKind,
    ) -> Option<Program> {
        let coverage = RefCell::new(HashMap::new());
        let run = Run {
            document,
            frame: plan.stroke_frame(frame),
            shrink: 1,
            coverage: Some(&coverage),
        };
        let nodes = tree(&plan.steps);
        let background = plan.background(document);
        let mut program = Program {
            puts: Vec::new(),
            sources: Vec::new(),
            edited: None,
            coverage: HashMap::new(),
        };
        match path_to(&nodes, target) {
            Some(path) => {
                self.reduce(&run, &nodes, &path, Some(background), &mut program)?;
            }
            // Not shown: the frame as it is.
            None => {
                let whole = self.stream(&run, &nodes, Some(background))?;
                program.puts.push(Put::Backdrop);
                program.sources.push(Held::Whole(Arc::new(whole)));
            }
        }
        program.coverage = coverage.into_inner();
        Some(program)
    }

    fn reduce(
        &mut self,
        run: &Run<'_>,
        siblings: &[Node],
        path: &[usize],
        background: Option<Pixel>,
        program: &mut Program,
    ) -> Option<()> {
        let at = path[0];
        // A clipped element reads its base even when a filter intervenes.
        // A pass-through base also needs the backdrop it was drawn over.
        let need_base =
            siblings[at].composite().clipped || matches!(siblings[at], Node::Filter(..));
        let base = siblings[..at]
            .iter()
            .rposition(Node::is_base)
            .filter(|_| need_base);
        let first = base.filter(|&i| siblings[i].through()).unwrap_or(at);
        let before = self.stream(run, &siblings[..first], background)?;
        program.puts.push(Put::Backdrop);
        program.sources.push(Held::Whole(Arc::new(before)));
        if let Some(base) = base.filter(|&i| i < first) {
            let mut kept = self.alone(run, &siblings[base])?;
            if let Some(moved) = siblings[base].composite().moved {
                let size = scaled_size(run.document.canvas, run.shrink);
                kept = Kept::Whole(crate::transform::whole(kept.source(), &moved, size));
            }
            program
                .puts
                .push(Put::Base(siblings[base].composite().opacity));
            program.sources.push(kept.into());
        }
        for (index, node) in siblings.iter().enumerate().skip(first) {
            self.lay(run, node, (index == at).then_some(&path[1..]), program)?;
        }
        Some(())
    }

    /// Keep isolated siblings as one surface. Pass-through groups have to
    /// blend with the live backdrop, so keep the children in drawing order.
    /// An empty path edits this node, None edits a different node.
    fn lay(
        &mut self,
        run: &Run<'_>,
        node: &Node,
        path: Option<&[usize]>,
        program: &mut Program,
    ) -> Option<()> {
        match node {
            Node::Group(_, mask, children) if node.through() => {
                program.puts.push(Put::BeginThrough);
                for (index, child) in children.iter().enumerate() {
                    let nested = path
                        .and_then(|p| p.split_first())
                        .filter(|(at, _)| **at == index)
                        .map(|(_, path)| path);
                    self.lay(run, child, nested, program)?;
                }
                if let Some((id, _)) = mask {
                    if path == Some(&[]) {
                        program.edited = Some(program.sources.len());
                    }
                    program
                        .sources
                        .push(Kept::Tiles(self.mask_own(run, *id)?).into());
                }
                program
                    .puts
                    .push(Put::EndThrough(mask.map(|(_, inverted)| inverted)));
                return Some(());
            }
            Node::Group(composite, mask, children) if path.is_some() => {
                let path = path.expect("editing this group or a child");
                program.puts.push(Put::Begin);
                if path.is_empty() {
                    let children = self.stream(run, children, None)?;
                    program.puts.push(Put::Backdrop);
                    program.sources.push(Held::Whole(Arc::new(children)));
                    program.edited = Some(program.sources.len());
                } else {
                    self.reduce(run, children, path, None, program)?;
                }
                if let Some((id, inverted)) = mask {
                    program.puts.push(Put::Mask(*inverted));
                    program
                        .sources
                        .push(Kept::Tiles(self.mask_own(run, *id)?).into());
                }
                program.puts.push(Put::End(*composite));
                return Some(());
            }
            Node::Paint(id, _) if path.is_some() => {
                program.edited = Some(program.sources.len());
                program
                    .sources
                    .push(Kept::Tiles(self.layer_own(run, *id)?).into());
            }
            Node::Filter(_, _, None) => {}
            Node::Filter(_, _, Some((id, _))) => {
                if path.is_some() {
                    program.edited = Some(program.sources.len());
                }
                program
                    .sources
                    .push(Kept::Tiles(self.mask_own(run, *id)?).into());
            }
            _ => program.sources.push(self.alone(run, node)?.into()),
        }
        program.puts.push(node.put());
        Some(())
    }

    /// `node` alone on a transparent surface.
    fn alone(&mut self, run: &Run<'_>, node: &Node) -> Option<Kept> {
        match node {
            Node::Paint(id, _) => self.layer_alone(run, *id).map(Kept::Tiles),
            Node::Group(_, mask, children) => {
                let mut pixmap = self.stream(run, children, None)?;
                if let Some((mask_id, inverted)) = mask {
                    let mask_surface = self.mask_own(run, *mask_id)?;
                    let [w, h] = [usize::from(pixmap.width()), usize::from(pixmap.height())];
                    let pixels = pixmap.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
                    for y in 0..h {
                        for x in 0..w {
                            let ma = mask_surface.pixel(x as u32, y as u32)[3];
                            let a = if *inverted { 255 - ma } else { ma };
                            if a == 0 {
                                pixels[y * w + x] = [0; 4];
                            } else if a < 255 {
                                pixels[y * w + x] = pixels[y * w + x]
                                    .map(|c| ((u16::from(c) * u16::from(a) + 255) >> 8) as u8);
                            }
                        }
                    }
                }
                Some(Kept::Whole(pixmap))
            }
            Node::Filter(..) => unreachable!("a filter has no surface of its own"),
        }
    }

    fn mask_own(&mut self, run: &Run<'_>, id: LayerId) -> Option<TiledSurface> {
        if self.is_stopped() {
            return None;
        }
        let mask = run.document.layer(id)?.mask.as_ref()?;
        let surface = self.draw_mask_alone(run.document, run.frame, run.shrink, mask);
        if let Some(coverage) = run.coverage
            && let Some(covered) = surface.alpha_coverage(self.thread_count(), mask.inverted)
        {
            coverage.borrow_mut().insert(SourceKind::Mask(id), covered);
        }
        Some(surface)
    }

    /// What paint layer `id` shows: its pixels over its outline.
    fn layer_alone(&mut self, run: &Run<'_>, id: LayerId) -> Option<TiledSurface> {
        let own = self.layer_own(run, id)?;
        let Some(LayerKind::Paint(paint)) = run.document.layer(id).map(|layer| &layer.kind) else {
            panic!("the plan was made from another document");
        };
        let shown = match crate::outline::Look::of(paint, run.shrink) {
            Some(look) => self.outlined(&own, &look),
            None => own,
        };
        if let Some(coverage) = run.coverage
            && let Some(covered) = shown.coverage(self.thread_count())
        {
            coverage.borrow_mut().insert(SourceKind::Layer(id), covered);
        }
        Some(shown)
    }

    fn layer_own(&mut self, run: &Run<'_>, id: LayerId) -> Option<TiledSurface> {
        if self.is_stopped() {
            return None;
        }
        let Some(LayerKind::Paint(paint)) = run.document.layer(id).map(|layer| &layer.kind) else {
            panic!("the plan was made from another document");
        };
        Some(self.draw_alone(run.document, run.frame, run.shrink, paint))
    }

    /// `nodes` as siblings over `background` (transparent without one).
    fn stream(
        &mut self,
        run: &Run<'_>,
        nodes: &[Node],
        background: Option<Pixel>,
    ) -> Option<Pixmap> {
        fn program(nodes: &[Node], puts: &mut Vec<Put>) {
            for node in nodes {
                match node {
                    Node::Paint(_, composite) => puts.push(Put::Over(*composite)),
                    Node::Group(_, mask, children) if node.through() => {
                        puts.push(Put::BeginThrough);
                        program(children, puts);
                        puts.push(Put::EndThrough(mask.map(|(_, inverted)| inverted)));
                    }
                    Node::Group(composite, mask, children) => {
                        puts.push(Put::Begin);
                        program(children, puts);
                        if let Some((_, inverted)) = mask {
                            puts.push(Put::Mask(*inverted));
                        }
                        puts.push(Put::End(*composite));
                    }
                    Node::Filter(..) => puts.push(node.put()),
                }
            }
        }
        let mut puts = Vec::new();
        program(nodes, &mut puts);
        let size = scaled_size(run.document.canvas, run.shrink);
        let mut stream = Stream::new(&puts, size, background, self.thread_count());
        self.feed(run, nodes, &mut stream)?;
        Some(stream.finish())
    }

    fn feed(&mut self, run: &Run<'_>, nodes: &[Node], stream: &mut Stream) -> Option<()> {
        for node in nodes {
            match node {
                Node::Paint(id, composite) => {
                    let surface = self.layer_alone(run, *id)?;
                    stream.step(Put::Over(*composite), Some(Kept::Tiles(surface)));
                }
                Node::Group(_, mask, children) if node.through() => {
                    stream.step(Put::BeginThrough, None);
                    self.feed(run, children, stream)?;
                    let source = match mask {
                        Some((id, _)) => Some(Kept::Tiles(self.mask_own(run, *id)?)),
                        None => None,
                    };
                    stream.step(Put::EndThrough(mask.map(|(_, inverted)| inverted)), source);
                }
                Node::Group(composite, mask, children) => {
                    stream.step(Put::Begin, None);
                    self.feed(run, children, stream)?;
                    if let Some((mask_id, inverted)) = mask {
                        let mask_surface = self.mask_own(run, *mask_id)?;
                        stream.step(Put::Mask(*inverted), Some(Kept::Tiles(mask_surface)));
                    }
                    stream.step(Put::End(*composite), None);
                }
                Node::Filter(_, _, Some((mask_id, _))) => {
                    let mask_surface = self.mask_own(run, *mask_id)?;
                    stream.step(node.put(), Some(Kept::Tiles(mask_surface)));
                }
                Node::Filter(_, _, None) => stream.step(node.put(), None),
            }
        }
        Some(())
    }
}
