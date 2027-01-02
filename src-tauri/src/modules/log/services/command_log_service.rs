use crate::modules::log::models::command_log::{
    ActiveModel as CommandLogActiveModel, CommandLog, CommandLogColumn, Entity as CommandLogEntity,
};
use crate::modules::robot::models::robot::{Entity as RobotEntity, Robot};
use crate::utils::pagination::{PaginatedResponse, PaginationParameters};
use chrono::{DateTime, Utc};
use sea_orm::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandLogWithRobot {
    #[serde(flatten)]
    pub command_log: CommandLog,
    pub robot: Option<Robot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandLogFilters {
    pub robot_id: Option<String>,
    pub owned_robot_id: Option<String>,
    pub status: Option<String>,
    pub command: Option<String>,
    pub started_after: Option<DateTime<Utc>>,
    pub started_before: Option<DateTime<Utc>>,
    pub completed_after: Option<DateTime<Utc>>,
    pub completed_before: Option<DateTime<Utc>>,
}

pub struct CommandLogService {
    connection: DatabaseConnection,
}

impl CommandLogService {
    pub fn new(connection: DatabaseConnection) -> Self {
        Self { connection }
    }

    //-------------------------------------------------------------------------//
    // Get Command Log by ID
    //-------------------------------------------------------------------------//
    pub async fn get_command_log(&self, id: String) -> Result<Option<CommandLog>, DbErr> {
        CommandLog::get(&self.connection, id).await
    }

    //-------------------------------------------------------------------------//
    // Create Command Log
    //-------------------------------------------------------------------------//
    pub async fn add_command_log(
        &self,
        command_log: CommandLogActiveModel,
    ) -> Result<CommandLog, DbErr> {
        command_log.insert(&self.connection).await
    }

    //-------------------------------------------------------------------------//
    // Update Command Log
    //-------------------------------------------------------------------------//
    pub async fn update_command_log(
        &self,
        command_log: CommandLogActiveModel,
    ) -> Result<CommandLog, DbErr> {
        command_log.update(&self.connection).await
    }

    //-------------------------------------------------------------------------//
    // Delete Command Log (Soft Delete)
    //-------------------------------------------------------------------------//
    pub async fn delete_command_log(&self, id: String) -> Result<(), DbErr> {
        CommandLogEntity::delete_by_id(id)
            .exec(&self.connection)
            .await?;
        Ok(())
    }

    pub async fn delete_all_command_logs(&self) -> Result<(), DbErr> {
        CommandLogEntity::delete_many()
            .exec(&self.connection)
            .await?;
        Ok(())
    }

    //-------------------------------------------------------------------------//
    // Get Command Logs Paginated
    //-------------------------------------------------------------------------//
    pub async fn get_command_logs_paginated(
        &self,
        filters: CommandLogFilters,
        pagination: PaginationParameters,
    ) -> Result<PaginatedResponse<CommandLogWithRobot>, DbErr> {
        let page = pagination.page.unwrap_or(1);
        let page_size = pagination.page_size.unwrap_or(20);
        let offset = (page - 1) * page_size;

        // Build the query with filters and join with robot
        let mut query = CommandLogEntity::find()
            .find_also_related(RobotEntity)
            .filter(CommandLogColumn::DeletedAt.is_null());

        // Apply filters
        if let Some(robot_id) = filters.robot_id {
            query = query.filter(CommandLogColumn::RobotId.eq(robot_id));
        }
        if let Some(owned_robot_id) = filters.owned_robot_id {
            query = query.filter(CommandLogColumn::OwnedRobotId.eq(owned_robot_id));
        }
        if let Some(status) = filters.status {
            query = query.filter(CommandLogColumn::Status.eq(status));
        }
        if let Some(command) = filters.command {
            query = query.filter(CommandLogColumn::Command.contains(command));
        }
        if let Some(started_after) = filters.started_after {
            query = query.filter(CommandLogColumn::StartedAt.gte(started_after));
        }
        if let Some(started_before) = filters.started_before {
            query = query.filter(CommandLogColumn::StartedAt.lte(started_before));
        }
        if let Some(completed_after) = filters.completed_after {
            query = query.filter(CommandLogColumn::CompletedAt.gte(completed_after));
        }
        if let Some(completed_before) = filters.completed_before {
            query = query.filter(CommandLogColumn::CompletedAt.lte(completed_before));
        }

        // Order by started_at descending (most recent first)
        query = query.order_by_desc(CommandLogColumn::StartedAt);

        // Get total count for pagination metadata
        let total_u64 = query.clone().count(&self.connection).await?;
        let total = total_u64 as usize;

        // Apply pagination
        let command_logs_with_robots = query
            .offset(offset as u64)
            .limit(page_size as u64)
            .all(&self.connection)
            .await?;

        // Transform the results to include robot data
        let command_logs_with_robots: Vec<CommandLogWithRobot> = command_logs_with_robots
            .into_iter()
            .map(|(command_log, robot)| CommandLogWithRobot { command_log, robot })
            .collect();

        // Calculate pagination metadata
        let total_pages = (total + page_size - 1) / page_size; // Ceiling division
        let has_next = page < total_pages;
        let has_previous = page > 1;

        Ok(PaginatedResponse {
            data: command_logs_with_robots,
            total,
            page,
            page_size,
            total_pages,
            has_next,
            has_previous,
        })
    }
}
