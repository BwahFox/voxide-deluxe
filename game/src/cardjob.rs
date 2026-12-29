//! A memory-card operation spread over frames, as `psx_mc::CardJob` does it,
//! without a second copy of the payload.
//!
//! The SDK's job queues every frame's 128 bytes. Nearly all of them are the
//! payload, which already sits in the save buffer, so that queue was as large
//! as the largest save (130 KB of the console's 2 MB). This one queues a word a
//! frame: the card frame, and either an offset into the caller's buffer or the
//! index of one of a few frames kept here (titles, icons, directory entries,
//! and the frames at the two ends of a file).
//!
//! The order of the writes, the commit waits and what a pulled card leaves are
//! the SDK's; the tests run both and compare every transaction.
//!
//! **The buffer must not change from the plan to [`Step::Done`].** Every save
//! in the game holds the screen until its job ends, and nothing else touches
//! the buffer in that time.

use psx_mc::{Block, Card, Error, Result, Step, DIR_FRAMES, FRAME_COUNT, FRAME_SIZE, SETTLE_VBLANKS};

type Frame = [u8; FRAME_SIZE];

/// `psx_mc`'s container header, ahead of every payload.
const CONTAINER_LEN: usize = 16;
const CONTAINER_MAGIC: [u8; 4] = *b"PMC1";

/// Frames of its own a job can hold. A format and a two-file save need 45 or
/// so (see the tests).
pub const LITERALS: usize = 64;

// A queued write: the card frame in the low ten bits, then whether it is one
// of `lit`, then that index or the offset in the buffer.
const FRAME_BITS: u32 = 10;
const LITERAL: u32 = 1 << FRAME_BITS;
const AT: u32 = FRAME_BITS + 1;
const _: () = assert!(FRAME_COUNT == 1 << FRAME_BITS);

/// The card as the planning closure sees it: see `psx_mc::Staged`.
pub struct Staged<'a, 's, const N: usize> {
    stage: &'a mut Stage<N>,
    src: &'s [u8],
    /// Where the payload of the next file written starts in `src`.
    start: usize,
    /// The payload bytes the next frame should hold, once a file is under way.
    next: Option<usize>,
}

// Whole words throughout, so the idle job is all zeroes and stays in `.bss`.
#[repr(C)]
struct Stage<const N: usize> {
    len: u32,
    lits: u32,
    queue: [u32; N],
    dir: [Frame; DIR_FRAMES],
    lit: [Frame; LITERALS],
}

impl<const N: usize> Stage<N> {
    #[inline]
    fn frame(&self, i: usize) -> u16 {
        (self.queue[i] & (LITERAL - 1)) as u16
    }

    /// The bytes queued write `i` sends.
    #[inline]
    fn bytes<'s>(&'s self, i: usize, src: &'s [u8]) -> Result<&'s Frame> {
        let q = self.queue[i];
        let at = (q >> AT) as usize;
        if q & LITERAL != 0 {
            return self.lit.get(at).ok_or(Error::OutOfRange);
        }
        src.get(at..at + FRAME_SIZE)
            .and_then(|s| s.try_into().ok())
            .ok_or(Error::OutOfRange)
    }
}

impl<'s, const N: usize> Staged<'_, 's, N> {
    /// The next file's payload is `src[start..]`, `src` being the buffer every
    /// `step` of this job is given. A file written without this, or whose
    /// bytes are not these, is still written right: its frames are kept whole,
    /// as many as there is room for.
    pub fn source(&mut self, src: &'s [u8], start: usize) {
        self.src = src;
        self.start = start;
        self.next = None;
    }
}

impl<const N: usize> Block for Staged<'_, '_, N> {
    #[optimize(size)]
    fn read_frame(&mut self, frame: u16, out: &mut Frame) -> Result<()> {
        for i in (0..self.stage.len as usize).rev() {
            if self.stage.frame(i) == frame {
                *out = *self.stage.bytes(i, self.src)?;
                return Ok(());
            }
        }
        *out = *self.stage.dir.get(frame as usize).ok_or(Error::OutOfRange)?;
        Ok(())
    }

    #[optimize(size)]
    fn write_frame(&mut self, frame: u16, data: &Frame) -> Result<()> {
        if frame as usize >= FRAME_COUNT {
            return Err(Error::OutOfRange);
        }
        let stage = &mut *self.stage;
        let i = stage.len as usize;
        if i == N {
            return Err(Error::NoSpace);
        }
        // Only bytes seen to be equal are ever referred to, so a wrong guess
        // here costs room and never a wrong frame.
        let held = self
            .next
            .filter(|&at| self.src.get(at..at + FRAME_SIZE) == Some(&data[..]));
        let word = match held {
            Some(at) => {
                self.next = Some(at + FRAME_SIZE);
                (at as u32) << AT
            }
            None => {
                self.next = (data[..4] == CONTAINER_MAGIC)
                    .then_some(self.start + FRAME_SIZE - CONTAINER_LEN);
                let n = stage.lits as usize;
                // A format writes the same empty entry and blank frame over
                // and over: those share one.
                let at = if n != 0 && stage.lit[n - 1] == *data {
                    n - 1
                } else if n == LITERALS {
                    return Err(Error::NoSpace);
                } else {
                    stage.lit[n] = *data;
                    stage.lits += 1;
                    n
                };
                LITERAL | (at as u32) << AT
            }
        };
        stage.queue[i] = word | frame as u32;
        stage.len += 1;
        Ok(())
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
#[repr(u32)]
enum Phase {
    Idle = 0,
    /// Reading the directory frame at `cursor`.
    Probe,
    NeedsPlan,
    /// Sending the queued frame at `cursor`.
    Write,
    /// Everything sent; waiting out the last commit.
    Drain,
}

/// See `psx_mc::CardJob`. `N` is the frame writes it can queue.
#[repr(C)]
pub struct CardJob<const N: usize> {
    phase: Phase,
    cursor: u32,
    /// The vblank count at which the card may be touched again.
    ready_at: u32,
    stage: Stage<N>,
}

impl<const N: usize> CardJob<N> {
    pub const fn new() -> Self {
        CardJob {
            phase: Phase::Idle,
            cursor: 0,
            ready_at: 0,
            stage: Stage {
                len: 0,
                lits: 0,
                queue: [0; N],
                dir: [[0; FRAME_SIZE]; DIR_FRAMES],
                lit: [[0; FRAME_SIZE]; LITERALS],
            },
        }
    }

    /// Start an operation: the next steps read the directory. Anything in
    /// progress is dropped (what it had already written stays written).
    pub fn begin(&mut self) {
        self.stage.len = 0;
        self.stage.lits = 0;
        self.cursor = 0;
        self.phase = Phase::Probe;
    }

    /// Drop the operation in progress. Frames already sent stay on the card.
    pub fn abort(&mut self) {
        self.stage.len = 0;
        self.stage.lits = 0;
        self.phase = Phase::Idle;
    }

    pub fn is_busy(&self) -> bool {
        self.phase != Phase::Idle
    }

    /// How far along the operation is, 0 to 256: the directory read is the
    /// first sixteenth and the frame writes the rest.
    pub fn progress_q8(&self) -> u32 {
        match self.phase {
            Phase::Idle => 0,
            Phase::Probe => self.cursor * 16 / DIR_FRAMES as u32,
            Phase::NeedsPlan => 16,
            Phase::Write => 16 + self.cursor * 240 / self.stage.len.max(1),
            Phase::Drain => 256,
        }
    }

    /// Advance by at most one card transaction. `now` is the vblank count and
    /// `src` the buffer the plan named with [`Staged::source`]. A card error
    /// ends the operation and is returned.
    #[optimize(size)]
    pub fn step<B: Block>(&mut self, dev: &mut B, now: u32, src: &[u8]) -> Result<Step> {
        match self.phase {
            Phase::Idle => return Ok(Step::Idle),
            Phase::NeedsPlan => return Ok(Step::NeedsPlan),
            _ if now.wrapping_sub(self.ready_at) >= 0x8000_0000 => return Ok(Step::Waiting),
            _ => {}
        }
        let i = self.cursor as usize;
        match self.phase {
            Phase::Probe => {
                if let Err(e) = dev.read_frame(i as u16, &mut self.stage.dir[i]) {
                    self.abort();
                    return Err(e);
                }
                if i + 1 < DIR_FRAMES {
                    self.cursor += 1;
                } else {
                    self.phase = Phase::NeedsPlan;
                }
                Ok(Step::Probing)
            }
            Phase::Write => {
                let sent = self
                    .stage
                    .bytes(i, src)
                    .and_then(|bytes| dev.write_frame_unsettled(self.stage.frame(i), bytes));
                if let Err(e) = sent {
                    self.abort();
                    return Err(e);
                }
                self.ready_at = now.wrapping_add(SETTLE_VBLANKS);
                if i + 1 < self.stage.len as usize {
                    self.cursor += 1;
                } else {
                    self.phase = Phase::Drain;
                }
                Ok(Step::Writing)
            }
            // `Drain`: the others returned above.
            _ => {
                self.abort();
                Ok(Step::Done)
            }
        }
    }

    /// Run the filesystem operations of this job on a [`Staged`] card, once
    /// `step` has returned [`Step::NeedsPlan`]. On `Err` the job is idle again
    /// and nothing was written.
    pub fn plan<'s, R>(
        &mut self,
        build: impl FnOnce(&mut Card<Staged<'_, 's, N>>) -> Result<R>,
    ) -> Result<R> {
        if self.phase != Phase::NeedsPlan {
            return Err(Error::Protocol);
        }
        self.stage.len = 0;
        self.stage.lits = 0;
        let mut card = Card::new(Staged {
            stage: &mut self.stage,
            src: &[],
            start: 0,
            next: None,
        });
        match build(&mut card) {
            Ok(value) => {
                self.cursor = 0;
                self.phase = if self.stage.len == 0 {
                    Phase::Drain
                } else {
                    Phase::Write
                };
                Ok(value)
            }
            Err(e) => {
                self.abort();
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psx_mc::{RamCard, CARD_SIZE};

    const N: usize = 1100;
    const FILES: [&str; 3] = ["BESLES-00000VOXW00", "BESLES-00000VOXR0A", "BESLES-00000VOXR0B"];

    #[derive(Clone, PartialEq, Debug)]
    enum Op {
        Read(u32, u16),
        Write(u32, u16, Vec<u8>),
    }

    /// A card that logs every transaction and can be pulled after some writes.
    struct Logged {
        card: Box<RamCard>,
        now: u32,
        log: Vec<Op>,
        left: usize,
    }

    impl Logged {
        fn on(image: &[u8]) -> Self {
            Logged { card: Box::new(RamCard::from_image(image).unwrap()), now: 0, log: vec![], left: usize::MAX }
        }
    }

    impl Block for Logged {
        fn read_frame(&mut self, f: u16, out: &mut Frame) -> Result<()> {
            self.log.push(Op::Read(self.now, f));
            self.card.read_frame(f, out)
        }
        fn write_frame(&mut self, _: u16, _: &Frame) -> Result<()> {
            panic!("a job keeps the commit wait itself");
        }
        fn write_frame_unsettled(&mut self, f: u16, data: &Frame) -> Result<()> {
            if self.left == 0 {
                return Err(Error::NoCard);
            }
            self.left -= 1;
            self.log.push(Op::Write(self.now, f, data.to_vec()));
            self.card.write_frame(f, data)
        }
    }

    /// What a save does to the card: maybe format, a region file, the world.
    #[derive(Clone, Copy)]
    struct Save {
        format: bool,
        part: usize,
        main: usize,
        names: (usize, usize),
    }

    fn icon<B: Block>(card: &mut Card<B>) -> Result<()> {
        // As card_icon patches a file's first two frames after its write.
        card.device().write_frame(64, &[0x53; FRAME_SIZE])?;
        card.device().write_frame(65, &[0x77; FRAME_SIZE])
    }

    fn new_way(dev: &mut Logged, buf: &[u8], s: Save, stats: &mut (usize, usize)) -> Result<()> {
        let mut job = Box::new(CardJob::<N>::new());
        job.begin();
        for now in 0..50_000 {
            dev.now = now;
            match job.step(dev, now, buf)? {
                Step::NeedsPlan => {
                    job.plan(|c| {
                        if s.format {
                            c.format()?;
                        }
                        if s.part != 0 {
                            c.device().source(buf, s.main);
                            c.write_in_place(FILES[s.names.1], "T", &buf[s.main..s.main + s.part])?;
                            icon(c)?;
                        }
                        c.device().source(buf, 0);
                        c.write_in_place(FILES[s.names.0], "T", &buf[..s.main])?;
                        icon(c)
                    })?;
                    stats.0 = stats.0.max(job.stage.len as usize);
                    stats.1 = stats.1.max(job.stage.lits as usize);
                }
                Step::Done => return Ok(()),
                _ => {}
            }
        }
        panic!("never finished");
    }

    fn sdk_way(dev: &mut Logged, buf: &[u8], s: Save) -> Result<()> {
        let mut job = Box::new(psx_mc::CardJob::<N>::new());
        job.begin();
        for now in 0..50_000 {
            dev.now = now;
            match job.step(dev, now)? {
                Step::NeedsPlan => job.plan(|c| {
                    if s.format {
                        c.format()?;
                    }
                    if s.part != 0 {
                        c.write_in_place(FILES[s.names.1], "T", &buf[s.main..s.main + s.part])?;
                        icon(c)?;
                    }
                    c.write_in_place(FILES[s.names.0], "T", &buf[..s.main])?;
                    icon(c)
                })?,
                Step::Done => return Ok(()),
                _ => {}
            }
        }
        panic!("never finished");
    }

    fn noise(len: usize, mut x: u32) -> Vec<u8> {
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect()
    }

    fn big_stack(f: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new().stack_size(64 << 20).spawn(f).unwrap().join().unwrap();
    }

    fn blank() -> Vec<u8> {
        vec![0; CARD_SIZE]
    }

    const FRESH: Save = Save { format: true, part: 0, main: 0, names: (0, 1) };

    #[test]
    fn every_transaction_is_the_sdk_jobs() {
        big_stack(|| {
            // Around the frame and block edges, and the largest there is.
            let lens = [1usize, 111, 112, 113, 240, 241, 7919, 7920, 7921, 16_111, 16_112, 16_113, 60_001, 106_000, 114_400];
            let mut stats = (0, 0);
            for (k, &main) in lens.iter().enumerate() {
                for part in [0, 13, 7920, 30_000] {
                    if main + part > 114_400 {
                        continue;
                    }
                    let mut image = blank();
                    // Onto a blank card, over it with other bytes, then over it
                    // with a world half the size (which frees blocks).
                    for round in 0..3u32 {
                        let main = if round == 2 { main.div_ceil(2) } else { main };
                        let part = if round == 2 { 0 } else { part };
                        let buf = noise(114_500, 77 + k as u32 * 8 + round);
                        let s = Save { format: round == 0, part, main, names: (0, 1 + round as usize % 2) };
                        let (mut a, mut b) = (Logged::on(&image), Logged::on(&image));
                        let (ra, rb) = (new_way(&mut a, &buf, s, &mut stats), sdk_way(&mut b, &buf, s));
                        assert_eq!(ra, rb, "{main} {part} {round}");
                        assert!(a.log == b.log, "{main} {part} {round}");
                        image = a.card.image().to_vec();
                        assert!(image[..] == b.card.image()[..]);
                    }
                }
            }
            println!("queued {} literals {}", stats.0, stats.1);
            assert!(stats.1 <= LITERALS - 8, "{} literals", stats.1);
        });
    }

    #[test]
    fn a_payload_of_one_repeated_byte_or_with_the_magic_inside_is_no_different() {
        big_stack(|| {
            let mut magic = noise(40_000, 5);
            for at in (112..40_000 - 4).step_by(128) {
                magic[at..at + 4].copy_from_slice(b"PMC1");
            }
            for buf in [vec![0u8; 40_000], vec![0x53; 40_000], magic] {
                let s = Save { part: 9_000, main: 31_000, ..FRESH };
                let (mut a, mut b) = (Logged::on(&blank()), Logged::on(&blank()));
                let mut stats = (0, 0);
                new_way(&mut a, &buf, s, &mut stats).unwrap();
                sdk_way(&mut b, &buf, s).unwrap();
                assert!(a.log == b.log);
                assert!(stats.1 < LITERALS, "{}", stats.1);
            }
        });
    }

    #[test]
    fn a_card_pulled_after_any_write_is_left_as_the_sdk_job_leaves_it() {
        big_stack(|| {
            let buf = noise(30_000, 9);
            let mut first = Logged::on(&blank());
            new_way(&mut first, &buf, Save { part: 5_000, main: 9_000, ..FRESH }, &mut (0, 0)).unwrap();
            let image = first.card.image().to_vec();
            let new = noise(30_000, 10);
            let s = Save { format: false, part: 6_000, main: 17_000, names: (0, 2) };
            for left in 0.. {
                let (mut a, mut b) = (Logged::on(&image), Logged::on(&image));
                a.left = left;
                b.left = left;
                let ra = new_way(&mut a, &new, s, &mut (0, 0));
                assert_eq!(ra, sdk_way(&mut b, &new, s));
                assert!(a.log == b.log, "pulled after {left}");
                if ra.is_ok() {
                    break;
                }
                assert_eq!(ra, Err(Error::NoCard));
            }
        });
    }

    #[test]
    fn a_file_with_no_source_named_is_refused_when_it_does_not_fit_and_right_when_it_does() {
        big_stack(|| {
            let buf = noise(40_000, 3);
            for (len, ok) in [(3_000, true), (40_000, false)] {
                let mut dev = Logged::on(&blank());
                let mut job = Box::new(CardJob::<N>::new());
                job.begin();
                let mut out = Ok(());
                for now in 0..5_000 {
                    match job.step(&mut dev, now, &[]).unwrap() {
                        Step::NeedsPlan => {
                            out = job.plan(|c| {
                                c.format()?;
                                c.write_in_place(FILES[0], "T", &buf[..len])
                            });
                        }
                        Step::Done | Step::Idle => break,
                        _ => {}
                    }
                }
                let wrote = dev.log.iter().any(|o| matches!(o, Op::Write(..)));
                assert_eq!((out.is_ok(), wrote), (ok, ok));
                if ok {
                    let mut back = vec![0; 40_000];
                    let n = Card::new(*dev.card).read(FILES[0], &mut back).unwrap();
                    assert!(back[..n] == buf[..len]);
                } else {
                    assert_eq!(out, Err(Error::NoSpace));
                }
            }
        });
    }

    #[test]
    fn the_idle_job_is_all_zero_bytes() {
        big_stack(|| {
            let job = Box::new(CardJob::<N>::new());
            let size = core::mem::size_of::<CardJob<N>>();
            // SAFETY: the job is whole words with no padding.
            let bytes = unsafe { core::slice::from_raw_parts(&*job as *const _ as *const u8, size) };
            assert!(bytes.iter().all(|&b| b == 0));
        });
    }
}
