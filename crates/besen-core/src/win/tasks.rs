//! Reads scheduled tasks. Nothing here changes any.

use super::com::Com;
use crate::Result;
use windows::{
    Win32::{
        Foundation::VARIANT_BOOL,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            TaskScheduler::{
                IExecAction, IRegisteredTask, ITaskFolder, ITaskService, TASK_ENUM_HIDDEN,
                TASK_TRIGGER_BOOT, TASK_TRIGGER_LOGON, TASK_TRIGGER_TYPE2, TaskScheduler,
            },
            Variant::VARIANT,
        },
    },
    core::{BSTR, Interface},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub name: String,
    /// Folder and name.
    pub path: String,
    pub enabled: bool,
    /// Programs with their arguments, possibly with environment variables. Some tasks run a
    /// component instead.
    pub programs: Vec<(String, String)>,
}

#[derive(Debug, Default)]
pub struct Tasks {
    pub tasks: Vec<Task>,
    /// Tasks and folders that could not be read.
    pub unreadable: u64,
}

/// Tasks that run when Windows starts or a user signs in, as far as the user may see them.
///
/// # Errors
/// Fails if the task scheduler does not answer.
pub fn at_start() -> Result<Tasks> {
    let _com = Com::new()?;
    let empty = VARIANT::default();
    // SAFETY: COM is initialized for this thread and all arguments outlive the calls.
    let root = unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        service.Connect(&empty, &empty, &empty, &empty)?;
        service.GetFolder(&BSTR::from(r"\"))?
    };
    let mut found = Tasks::default();
    let mut pending = vec![root];
    while let Some(folder) = pending.pop() {
        if let Err(error) = read_folder(&folder, &mut pending, &mut found) {
            tracing::debug!(%error, "folder of tasks not readable");
            found.unreadable += 1;
        }
    }
    Ok(found)
}

fn read_folder(
    folder: &ITaskFolder,
    pending: &mut Vec<ITaskFolder>,
    found: &mut Tasks,
) -> windows::core::Result<()> {
    // SAFETY: only calls methods of live objects with valid arguments. Collections start at 1.
    unsafe {
        let folders = folder.GetFolders(0)?;
        for i in 1..=folders.Count()? {
            pending.push(folders.get_Item(&VARIANT::from(i))?);
        }
        let tasks = folder.GetTasks(TASK_ENUM_HIDDEN.0)?;
        for i in 1..=tasks.Count()? {
            match tasks
                .get_Item(&VARIANT::from(i))
                .and_then(|t| read_task(&t))
            {
                Ok(task) => found.tasks.extend(task),
                Err(error) => {
                    tracing::debug!(%error, "task not readable");
                    found.unreadable += 1;
                }
            }
        }
    }
    Ok(())
}

fn text(string: &BSTR) -> String {
    String::from_utf16_lossy(string)
}

/// `None` if the task has nothing to do with the start.
fn read_task(task: &IRegisteredTask) -> windows::core::Result<Option<Task>> {
    // SAFETY: only calls methods of live objects; all results are written to live variables.
    unsafe {
        let definition = task.Definition()?;
        let triggers = definition.Triggers()?;
        let mut count = 0;
        triggers.Count(&mut count)?;
        let mut at_start = false;
        for i in 1..=count {
            let trigger = triggers.get_Item(i)?;
            let (mut kind, mut enabled) = (TASK_TRIGGER_TYPE2::default(), VARIANT_BOOL::default());
            trigger.Type(&mut kind)?;
            trigger.Enabled(&mut enabled)?;
            at_start |=
                enabled.as_bool() && [TASK_TRIGGER_BOOT, TASK_TRIGGER_LOGON].contains(&kind);
        }
        if !at_start {
            return Ok(None);
        }
        let actions = definition.Actions()?;
        actions.Count(&mut count)?;
        let mut programs = vec![];
        for i in 1..=count {
            if let Ok(action) = actions.get_Item(i)?.cast::<IExecAction>() {
                let (mut path, mut arguments) = (BSTR::new(), BSTR::new());
                action.Path(&mut path)?;
                action.Arguments(&mut arguments)?;
                programs.push((text(&path), text(&arguments)));
            }
        }
        Ok(Some(Task {
            name: text(&task.Name()?),
            path: text(&task.Path()?),
            enabled: task.Enabled()?.as_bool(),
            programs,
        }))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_tasks_of_windows() {
        let found = super::at_start().unwrap();
        // Every Windows has some of its own.
        assert!(
            found
                .tasks
                .iter()
                .any(|t| t.path.starts_with(r"\Microsoft\Windows\"))
        );
        assert!(found.tasks.iter().all(|t| t.path.ends_with(&t.name)));
    }
}
