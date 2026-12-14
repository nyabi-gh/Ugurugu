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
use crate::plan::{Composite, RenderPlan, Step};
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
            Step::Begin(_) => levels.push((None, Vec::new())),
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

/// The child indices from the top that lead to paint layer `layer`.
fn path_to(nodes: &[Node], layer: LayerId) -> Option<Vec<usize>> {
    nodes
        .iter()
        .enumerate()
        .find_map(|(index, node)| match node {
            Node::Paint(id, _) => (*id == layer).then(|| vec![index]),
            Node::Group(_, _, children) => path_to(children, layer).map(|mut rest| {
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
    pub coverage: HashMap<LayerId, Coverage>,
}

/// What the renderer needs to run nodes one step at a time.
struct Run<'a> {
    document: &'a Document,
    frame: Option<u32>,
    shrink: u32,
    /// Takes note of what each paint layer drawn covers.
    coverage: Option<&'a RefCell<HashMap<LayerId, Coverage>>>,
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
        layer: LayerId,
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
        match path_to(&nodes, layer) {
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
        let element = &siblings[at];
        let before = self.stream(run, &siblings[..at], background)?;
        program.puts.push(Put::Backdrop);
        program.sources.push(Held::Whole(Arc::new(before)));
        if element.composite().clipped
            && let Some(base) = siblings[..at].iter().rposition(Node::is_base)
        {
            let mut kept = self.alone(run, &siblings[base])?;
            // The base is cut to where it is shown.
            if let Some(moved) = siblings[base].composite().moved {
                let size = scaled_size(run.document.canvas, run.shrink);
                kept = Kept::Whole(crate::transform::whole(kept.source(), &moved, size));
            }
            program
                .puts
                .push(Put::Base(siblings[base].composite().opacity));
            program.sources.push(kept.into());
        }
        match element {
            Node::Paint(id, composite) => {
                let kept = Kept::Tiles(self.layer_own(run, *id)?);
                program.edited = Some(program.sources.len());
                program.puts.push(Put::Over(*composite));
                program.sources.push(kept.into());
            }
            Node::Group(composite, mask, children) => {
                program.puts.push(Put::Begin);
                self.reduce(run, children, &path[1..], None, program)?;
                if let Some((mask_id, inverted)) = mask {
                    let mask_surface = self.mask_own(run, *mask_id)?;
                    program.puts.push(Put::Mask(*inverted));
                    program.sources.push(Kept::Tiles(mask_surface).into());
                }
                program.puts.push(Put::End(*composite));
            }
            Node::Filter(..) => unreachable!("the path leads to a paint layer"),
        }
        // What comes after, each on its own with what is clipped to it, and
        // laid over in turn as a full render lays it: put together ahead of
        // time, layers round differently (decisions.md section 2).
        let rest = &siblings[at + 1..];
        let mut index = self.each_clipped(run, rest, 0, program)?;
        while let Some(node) = rest.get(index) {
            self.lay(run, node, program)?;
            index = self.each_clipped(run, rest, index + 1, program)?;
        }
        Some(())
    }

    /// Puts the clipped nodes of `nodes` from `index` on into `program` on
    /// their own; returns the index after them.
    fn each_clipped(
        &mut self,
        run: &Run<'_>,
        nodes: &[Node],
        mut index: usize,
        program: &mut Program,
    ) -> Option<usize> {
        while let Some(node) = nodes.get(index).filter(|node| node.composite().clipped) {
            self.lay(run, node, program)?;
            index += 1;
        }
        Some(index)
    }

    /// Puts `node` into `program` on its own: a filter as it is (plus its mask
    /// when masked), anything else drawn alone as a source.
    fn lay(&mut self, run: &Run<'_>, node: &Node, program: &mut Program) -> Option<()> {
        match node {
            Node::Filter(_, _, None) => {}
            Node::Filter(_, _, Some((mask_id, _))) => {
                let mask_surface = self.mask_own(run, *mask_id)?;
                program.sources.push(Kept::Tiles(mask_surface).into());
            }
            _ => {
                let kept = self.alone(run, node)?;
                program.sources.push(kept.into());
            }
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
        Some(self.draw_mask_alone(run.document, run.frame, run.shrink, mask))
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
            coverage.borrow_mut().insert(id, covered);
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
