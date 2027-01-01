use loco_rs::prelude::*;
use sea_orm::{QueryOrder, QuerySelect, QueryTrait, Select, SqlErr};

pub use super::_entities::class_memberships::{self, ActiveModel, Column, Entity, Model};
use super::{
    _entities::{classes, users},
    ClassMembershipRole,
};

#[async_trait::async_trait]
impl ActiveModelBehavior for ActiveModel {
    async fn before_save<C>(self, _db: &C, insert: bool) -> std::result::Result<Self, DbErr>
    where
        C: ConnectionTrait,
    {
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
    /// The memberships a user may see: all of them for an admin, otherwise
    /// their own and those in the classes they run.
    #[must_use]
    pub fn visible_to(user: &users::Model) -> Select<Self> {
        if user.is_admin() {
            return Self::find();
        }
        let mut visible = Condition::any().add(Column::UserId.eq(user.id));
        if user.can_teach() {
            let owned = classes::Entity::find()
                .select_only()
                .column(classes::Column::Id)
                .filter(classes::Column::OwnerId.eq(user.id))
                .into_query();
            visible = visible.add(Column::ClassId.in_subquery(owned));
        }
        Self::find().filter(visible)
    }
}

impl Model {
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

    /// Adds a user to a class.
    ///
    /// # Errors
    /// `EntityAlreadyExists` when the user is already in the class, or a DB
    /// error.
    pub async fn enroll(
        db: &DatabaseConnection,
        class_id: i64,
        user_id: i64,
        role: ClassMembershipRole,
    ) -> ModelResult<Self> {
        ActiveModel {
            class_id: ActiveValue::Set(class_id),
            user_id: ActiveValue::Set(user_id),
            role: ActiveValue::Set(role),
            ..Default::default()
        }
        .insert(db)
        .await
        .map_err(|err| match err.sql_err() {
            Some(SqlErr::UniqueConstraintViolation(_)) => ModelError::EntityAlreadyExists {},
            _ => err.into(),
        })
    }

    /// The membership of one user in one class, if any.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn find_for(
        db: &DatabaseConnection,
        class_id: i64,
        user_id: i64,
    ) -> ModelResult<Option<Self>> {
        Ok(Entity::find()
            .filter(Column::ClassId.eq(class_id))
            .filter(Column::UserId.eq(user_id))
            .one(db)
            .await?)
    }

    /// The class roster, newest first.
    ///
    /// # Errors
    /// When there is a DB query error.
    pub async fn roster(
        db: &DatabaseConnection,
        class_id: i64,
    ) -> ModelResult<Vec<(Self, users::Model)>> {
        Ok(Entity::find()
            .filter(Column::ClassId.eq(class_id))
            .find_also_related(users::Entity)
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .all(db)
            .await?
            .into_iter()
            .filter_map(|(membership, user)| user.map(|user| (membership, user)))
            .collect())
    }
}

impl ActiveModel {
    /// Switches a member between TA and student.
    ///
    /// # Errors
    /// When there is a DB error.
    pub async fn change_role(
        mut self,
        db: &DatabaseConnection,
        role: ClassMembershipRole,
    ) -> ModelResult<Model> {
        self.role = ActiveValue::Set(role);
        Ok(self.update(db).await?)
    }
}
