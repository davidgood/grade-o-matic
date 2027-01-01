use std::collections::HashMap;

use loco_rs::prelude::*;
use sea_orm::{
    LoaderTrait, Order, QueryOrder, QuerySelect, QueryTrait, Select,
    sea_query::{NullOrdering, SelectStatement},
};
use serde::{Deserialize, Serialize};

pub use super::_entities::classes::{self, ActiveModel, Column, Entity, Model};
use super::{
    _entities::{assignments, class_memberships, users},
    uploaded_files,
};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ClassParams {
    pub title: String,
    pub description: Option<String>,
    pub term: Option<String>,
}

#[derive(Debug, Validate)]
pub struct Validator {
    #[validate(
        length(max = 255, message = "Title cannot exceed 255 characters"),
        custom(function = "super::not_blank", message = "Title is required")
    )]
    pub title: String,
}

impl Validatable for ActiveModel {
    fn validator(&self) -> Box<dyn Validate> {
        Box::new(Validator {
            title: self.title.as_ref().to_owned(),
        })
    }
}

#[async_trait::async_trait]
impl ActiveModelBehavior for ActiveModel {
    async fn before_save<C>(self, _db: &C, insert: bool) -> std::result::Result<Self, DbErr>
    where
        C: ConnectionTrait,
    {
        self.validate()?;
        if !insert && self.updated_at.is_unchanged() {
            let mut this = self;
            this.updated_at = ActiveValue::Set(chrono::Utc::now().into());
            Ok(this)
        } else {
            Ok(self)
        }
    }
}

impl Entity {
    /// The classes a user may see: all of them for an admin, otherwise those
    /// they own or belong to.
    #[must_use]
    pub fn visible_to(user: &users::Model) -> Select<Self> {
        if user.is_admin() {
            return Self::find();
        }
        let joined = class_memberships::Entity::find()
            .select_only()
            .column(class_memberships::Column::ClassId)
            .filter(class_memberships::Column::UserId.eq(user.id))
            .into_query();
        Self::find().filter(
            Condition::any()
                .add(Column::OwnerId.eq(user.id))
                .add(Column::Id.in_subquery(joined)),
        )
    }
}

impl Model {
    /// Only the owning instructor, or an admin, may change a class. Owning it
    /// is not enough for someone who is no longer an instructor.
    #[must_use]
    pub fn is_managed_by(&self, user: &users::Model) -> bool {
        user.is_admin() || (user.can_teach() && self.owner_id == user.id)
    }

    /// The public ids of some records, by internal id.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn pids(
        db: &DatabaseConnection,
        ids: impl IntoIterator<Item = i64> + Send,
    ) -> ModelResult<HashMap<i64, Uuid>> {
        let ids: Vec<i64> = ids.into_iter().collect();
        Ok(Entity::find()
            .select_only()
            .columns([Column::Id, Column::Pid])
            .filter(Column::Id.is_in(ids))
            .into_tuple::<(i64, Uuid)>()
            .all(db)
            .await?
            .into_iter()
            .collect())
    }

    /// A subquery for the internal id behind a public one.
    #[must_use]
    pub fn ids_of(pid: Uuid) -> SelectStatement {
        Entity::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::Pid.eq(pid))
            .into_query()
    }

    /// Deletes the class and all it holds, returning where its files are stored
    /// so the caller can delete those too.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn delete_with_files(self, db: &DatabaseConnection) -> ModelResult<Vec<String>> {
        let txn = db.begin().await?;
        let of_class = assignments::Column::ClassId.eq(self.id);
        let paths = uploaded_files::Model::delete_for_assignments(&txn, of_class).await?;
        self.delete(&txn).await?;
        txn.commit().await?;
        Ok(paths)
    }

    /// Finds a record by its public id.
    ///
    /// # Errors
    /// `EntityNotFound` when there is none, or a DB query error.
    pub async fn find_by_pid(db: &DatabaseConnection, pid: Uuid) -> ModelResult<Self> {
        Entity::find()
            .filter(Column::Pid.eq(pid))
            .one(db)
            .await?
            .ok_or_else(|| ModelError::EntityNotFound)
    }

    /// The classes a user may see, ordered by title.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn list_visible(
        db: &DatabaseConnection,
        user: &users::Model,
    ) -> ModelResult<Vec<Self>> {
        Ok(Entity::visible_to(user)
            .order_by_asc(Column::Title)
            .order_by_asc(Column::Id)
            .all(db)
            .await?)
    }

    /// Classes a user is enrolled in, ordered by term and title.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn list_for_member(db: &DatabaseConnection, user_id: i64) -> ModelResult<Vec<Self>> {
        Ok(Entity::find()
            .inner_join(class_memberships::Entity)
            .filter(class_memberships::Column::UserId.eq(user_id))
            .order_by_with_nulls(Column::Term, Order::Asc, NullOrdering::First)
            .order_by_asc(Column::Title)
            .order_by_asc(Column::Id)
            .all(db)
            .await?)
    }

    /// The classes a user may see, each with its assignments (latest due first).
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn list_visible_with_assignments(
        db: &DatabaseConnection,
        user: &users::Model,
    ) -> ModelResult<Vec<(Self, Vec<assignments::Model>)>> {
        let classes = Self::list_visible(db, user).await?;
        let assignments = classes
            .load_many(
                assignments::Entity::find()
                    .order_by_with_nulls(
                        assignments::Column::DueAt,
                        Order::Desc,
                        NullOrdering::Last,
                    )
                    .order_by_asc(assignments::Column::Title),
                db,
            )
            .await?;
        Ok(classes.into_iter().zip(assignments).collect())
    }

    /// Creates a class owned by `owner_id`, recording who created it.
    ///
    /// # Errors
    /// When the class is invalid or there is a DB error.
    pub async fn create(
        db: &DatabaseConnection,
        params: &ClassParams,
        owner_id: i64,
        actor_id: i64,
    ) -> ModelResult<Self> {
        let item = ActiveModel {
            title: ActiveValue::Set(params.title.clone()),
            description: ActiveValue::Set(params.description.clone()),
            term: ActiveValue::Set(params.term.clone()),
            owner_id: ActiveValue::Set(owner_id),
            created_by: ActiveValue::Set(Some(actor_id)),
            modified_by: ActiveValue::Set(Some(actor_id)),
            ..Default::default()
        };
        // Checked here as well as in `before_save`, whose errors reach callers
        // as a database error (a 500) instead of a validation error (a 400).
        item.validate()?;
        Ok(item.insert(db).await?)
    }
}

impl ActiveModel {
    /// Changes the class details, recording who changed them.
    ///
    /// # Errors
    /// When the class is invalid or there is a DB error.
    pub async fn update_details(
        mut self,
        db: &DatabaseConnection,
        params: &ClassParams,
        actor_id: i64,
    ) -> ModelResult<Model> {
        self.set_details(params, actor_id);
        self.validate()?;
        Ok(self.update(db).await?)
    }

    /// Changes the class details and hands the class to another owner.
    ///
    /// # Errors
    /// When the class is invalid or there is a DB error.
    pub async fn update_and_transfer(
        mut self,
        db: &DatabaseConnection,
        params: &ClassParams,
        owner_id: i64,
        actor_id: i64,
    ) -> ModelResult<Model> {
        self.set_details(params, actor_id);
        self.owner_id = ActiveValue::Set(owner_id);
        self.validate()?;
        Ok(self.update(db).await?)
    }

    /// Sets the Docker image assignments use unless they name their own.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn set_docker_image(
        mut self,
        db: &DatabaseConnection,
        image: Option<String>,
        actor_id: i64,
    ) -> ModelResult<Model> {
        self.docker_image = ActiveValue::Set(image);
        self.modified_by = ActiveValue::Set(Some(actor_id));
        Ok(self.update(db).await?)
    }

    fn set_details(&mut self, params: &ClassParams, actor_id: i64) {
        self.title = ActiveValue::Set(params.title.clone());
        self.description = ActiveValue::Set(params.description.clone());
        self.term = ActiveValue::Set(params.term.clone());
        self.modified_by = ActiveValue::Set(Some(actor_id));
    }
}
