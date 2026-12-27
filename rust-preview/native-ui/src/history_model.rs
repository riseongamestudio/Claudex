//! Keep delegate identity (open groups, selection and animations) when paging.
//! One notification per page, never one shift per message or a model reset.
use crate::{App, Message};
use slint::{Model, ModelError, ModelNotify, ModelRc, ModelTracker};
use std::{cell::RefCell, collections::VecDeque};

struct History {
    rows: RefCell<VecDeque<Message>>,
    notify: ModelNotify,
}

impl Model for History {
    type Data = Message;
    fn row_count(&self) -> usize {
        self.rows.borrow().len()
    }
    fn row_data(&self, index: usize) -> Option<Message> {
        self.rows.borrow().get(index).cloned()
    }
    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn set_row_data(&self, index: usize, row: Message) {
        self.rows.borrow_mut()[index] = row;
        self.notify.row_changed(index);
    }
    fn insert_row(&self, index: usize, row: Message) -> Result<(), ModelError> {
        if index > self.row_count() {
            return Err(ModelError::out_of_bounds(self.row_count()));
        }
        self.rows.borrow_mut().insert(index, row);
        self.notify.row_added(index, 1);
        Ok(())
    }
    fn remove_row(&self, index: usize) -> Result<(), ModelError> {
        if self.rows.borrow_mut().remove(index).is_none() {
            return Err(ModelError::out_of_bounds(self.row_count()));
        }
        self.notify.row_removed(index, 1);
        Ok(())
    }
}
pub fn new(rows: Vec<Message>) -> ModelRc<Message> {
    ModelRc::new(History {
        rows: RefCell::new(rows.into()),
        notify: ModelNotify::default(),
    })
}

pub fn remove(model: &ModelRc<Message>, index: usize) {
    if let Some(history) = model.as_any().downcast_ref::<History>()
        && index < history.rows.borrow().len()
    {
        history.rows.borrow_mut().remove(index);
        history.notify.row_removed(index, 1);
    }
}

pub fn prepend(model: &ModelRc<Message>, mut page: Vec<Message>) -> ModelRc<Message> {
    if page.is_empty() {
        return model.clone();
    }
    if let Some(history) = model.as_any().downcast_ref::<History>() {
        let count = page.len();
        {
            let mut rows = history.rows.borrow_mut();
            rows.reserve(count);
            for msg in page.into_iter().rev() {
                rows.push_front(msg);
            }
        }
        history.notify.row_added(0, count);
        model.clone()
    } else {
        page.extend(model.iter());
        new(page)
    }
}

pub fn insert_older(ui: &App, page: Vec<Message>) {
    if page.is_empty() {
        return;
    }
    if !ui.get_follow_end() {
        ui.set_anchor_index(ui.get_anchor_index() + page.len() as i32);
        ui.set_anchor_height(ui.get_chat_height().max(1.));
    }
    let current = ui.get_messages();
    let updated = prepend(&current, page);
    if current != updated {
        ui.set_messages(updated);
    }
}
