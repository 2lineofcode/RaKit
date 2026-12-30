//! Editing, validating and saving command templates.

use super::*;

enum Write {
    Save(SavedCommand),
    Delete(i64),
}

impl Palette {
    /// Start a new saved command from one already typed.
    pub fn save_command(&mut self, command: String, window: &mut Window, cx: &mut Context<Self>) {
        let entry = SavedCommand {
            id: None,
            name: String::new(),
            command,
            template: false,
            arguments: Vec::new(),
        };
        self.edit(entry, window, cx);
    }

    pub(super) fn edit(
        &mut self,
        entry: SavedCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = cx.new(|cx| InputState::new(window, cx));
        name.update(cx, |input, cx| input.insert(entry.name, window, cx));
        let command = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 10)
                .placeholder("git switch -- {{branch}}")
        });
        command.update(cx, |input, cx| input.insert(entry.command, window, cx));
        name.focus_handle(cx).focus(window, cx);
        let events = [
            cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save(window, cx);
                }
            }),
            cx.subscribe_in(
                &command,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        this.error = None;
                        this.sync_fields(window, cx);
                    }
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => this.save(window, cx),
                    _ => {}
                },
            ),
        ];
        self.error = None;
        self.mode = Mode::Edit(Editor {
            id: entry.id,
            name,
            command,
            // A new command takes arguments unless switched off.
            template: entry.template || entry.id.is_none(),
            previous: entry.arguments,
            fields: HashMap::new(),
            deleting: false,
            _events: events,
        });
        self.sync_fields(window, cx);
    }

    /// The arguments the command names, or why they cannot be read.
    pub(super) fn arguments(&self, cx: &App) -> Result<Vec<saved::Argument>, &'static str> {
        let Mode::Edit(editor) = &self.mode else {
            return Ok(Vec::new());
        };
        if !editor.template {
            return Ok(Vec::new());
        }
        let template = saved::parse_template(&editor.command.read(cx).value())?;
        let mut arguments = saved::template_arguments(&template, &editor.previous);
        for argument in &mut arguments {
            if let Some(field) = editor.fields.get(&argument.name) {
                argument.default_value = field.value.read(cx).value().to_string();
                argument.required = field.required;
            }
        }
        Ok(arguments)
    }

    /// Give every argument its fields; typed values survive edits to the command.
    pub(super) fn sync_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Ok(arguments) = self.arguments(cx) else {
            return;
        };
        let Mode::Edit(editor) = &mut self.mode else {
            return;
        };
        for argument in arguments {
            editor.fields.entry(argument.name).or_insert_with(|| {
                let value = cx.new(|cx| InputState::new(window, cx));
                value.update(cx, |input, cx| {
                    input.insert(argument.default_value, window, cx)
                });
                let events = cx.subscribe(&value, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                });
                Field {
                    value,
                    required: argument.required,
                    _events: events,
                }
            });
        }
    }

    /// Insert a placeholder with a free name at the cursor.
    pub(super) fn add_argument(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let names = self.arguments(cx).unwrap_or_default();
        let Mode::Edit(editor) = &mut self.mode else {
            return;
        };
        let mut name = "arg".to_owned();
        let mut index = 2;
        while names.iter().any(|argument| argument.name == name) {
            name = format!("arg{index}");
            index += 1;
        }
        editor.template = true;
        let command = editor.command.clone();
        command.update(cx, |input, cx| {
            input.insert(format!("{{{{{name}}}}}"), window, cx)
        });
        command.focus_handle(cx).focus(window, cx);
        self.sync_fields(window, cx);
    }

    pub(super) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let arguments = self.arguments(cx);
        if !self.writable() {
            cx.notify();
            return;
        }
        let Mode::Edit(editor) = &self.mode else {
            return;
        };
        if editor.deleting {
            if let Some(id) = editor.id {
                self.write(Write::Delete(id), window, cx);
            }
            return;
        }
        let entry = arguments.and_then(|arguments| {
            let entry = SavedCommand {
                id: editor.id,
                name: editor.name.read(cx).value().to_string(),
                command: editor.command.read(cx).value().to_string(),
                template: editor.template,
                arguments,
            };
            entry.validate().map(|()| entry)
        });
        match entry {
            Ok(entry) => self.write(Write::Save(entry), window, cx),
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    /// A failed write keeps the form and what was typed in it.
    fn write(&mut self, write: Write, window: &mut Window, cx: &mut Context<Self>) {
        let data = self.data.clone();
        if self.writing.is_some() {
            return;
        }
        let task = cx.background_spawn(async move {
            match write {
                Write::Save(entry) => saved::save(&data, &entry),
                Write::Delete(id) => saved::delete(&data, id),
            }
        });
        self.writing = Some(cx.spawn_in(window, async move |this, cx| {
            let written = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.writing = None;
                match written {
                    Ok(()) => {
                        if matches!(this.mode, Mode::Edit(_)) {
                            this.back(window, cx);
                        }
                        this.reload(cx);
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn insert_filled(&mut self, cx: &mut Context<Self>) {
        let Mode::Fill(fill) = &self.mode else {
            return;
        };
        let values = fill_values(fill, cx);
        match saved::expand(&fill.entry.command, &fill.entry.arguments, &values) {
            Ok(command) => cx.emit(Event::Choose(Choice::Insert(command, true))),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }
}

pub(super) fn fill_values(fill: &Fill, cx: &App) -> HashMap<String, String> {
    fill.entry
        .arguments
        .iter()
        .zip(&fill.values)
        .map(|(argument, input)| (argument.name.clone(), input.read(cx).value().to_string()))
        .collect()
}
