//! Timed notifications. The host shows each frame by itself, so the app may be closed.
use crate::modules::{ModuleValue, notifications::*};
use crate::validate::{self, YEAR_MS, check, time, valid_id, whole};
use perigee_types::{ModuleFault, Value};

/// Frames that one group may hold.
pub const MAX_FRAMES: usize = 256;
/// Redrawing more often would keep the device awake.
const MIN_REDRAW_MS: f64 = 60_000.0;

/// One look of a notification. It is on screen from `from_ms` until just before `end_ms`.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub from_ms: f64,
    pub end_ms: f64,
    pub notice: PostArgs,
}

/// Every frame of one group. Frames with the same ID replace each other on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameSet {
    pub group: String,
    pub frames: Vec<Frame>,
    /// How often a bar that follows the clock is drawn again while it is on screen.
    pub redraw_every_ms: Option<f64>,
}

impl TryFrom<ScheduleFramesArgs> for FrameSet {
    type Error = ModuleFault;

    fn try_from(args: ScheduleFramesArgs) -> Result<Self, ModuleFault> {
        check(valid_id(&args.group), "invalid frame group")?;
        check(args.frames.len() <= MAX_FRAMES, "too many frames")?;
        let redraw = args.redraw_every_ms;
        check(
            redraw.is_none_or(|ms| whole(ms, MIN_REDRAW_MS, YEAR_MS)),
            "frames redraw at most once a minute",
        )?;
        Ok(Self {
            group: args.group,
            frames: (args.frames.into_iter().map(Frame::try_from)).collect::<Result<_, _>>()?,
            redraw_every_ms: redraw,
        })
    }
}

impl TryFrom<ScheduleFramesArgsFrames> for Frame {
    type Error = ModuleFault;

    fn try_from(frame: ScheduleFramesArgsFrames) -> Result<Self, ModuleFault> {
        let (from_ms, end_ms) = (frame.from_ms, frame.expires_ms.unwrap_or(frame.to_ms));
        check(
            [from_ms, frame.to_ms, end_ms]
                .map(Some)
                .into_iter()
                .all(time)
                && frame.to_ms > from_ms
                && end_ms >= from_ms,
            "invalid frame times",
        )?;
        // The content has the fields of a post except its ID and time, and follows the same rules.
        let mut content = frame.content.into_module_value()?;
        if let Value::Record(fields) = &mut content {
            fields.insert("id".into(), Value::Str(frame.id));
        }
        let notice = PostArgs::from_module_value(content)?;
        validate::post(&notice)?;
        Ok(Self {
            from_ms,
            end_ms,
            notice,
        })
    }
}
