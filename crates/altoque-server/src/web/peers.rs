//! Lo que hacen las versiones personales, además de ver los almacenes: unirse, presentarse y contar su actividad.

use std::sync::Arc;

use altoque_core::hub::api::{HubInfo, JoinNonce, JoinRequest, MAX_REPORTS, Profile, TransferReport};
use axum::Json;
use axum::extract::State;
use http::StatusCode;

use super::auth::{Device, Visitor};
use crate::Hub;
use crate::failure::{Failure, Result};

type Shared = State<Arc<Hub>>;

pub async fn join(State(hub): Shared, Device(id): Device, Json(request): Json<JoinRequest>) -> Result<Json<JoinNonce>> {
    let nonce = hub.devices.begin_join(&id, request).ok_or_else(|| Failure::new(StatusCode::TOO_MANY_REQUESTS, "wait"))?;
    Ok(Json(JoinNonce { nonce: hex::encode(nonce) }))
}

pub async fn reveal(
    State(hub): Shared,
    visitor: Visitor,
    Device(id): Device,
    Json(own): Json<JoinNonce>,
) -> Result<Json<HubInfo>> {
    let auto = hub.config.read(|c| c.auto_accept);
    if !hub.devices.finish_join(&hub.identity.device_id, &id, &own.nonce, auto)? {
        return Err(Failure::forbidden());
    }
    altoque_core::log::write(format!("Pidió unirse: {}", hub.devices.name_of(&id).unwrap_or_default()));
    Ok(Json(hub.info_for(&Visitor { member: hub.devices.is_member(&id), ..visitor })))
}

pub async fn leave(State(hub): Shared, Device(id): Device) -> Result<()> {
    Ok(hub.devices.remove(&id)?)
}

pub async fn profile(State(hub): Shared, Device(id): Device, Json(profile): Json<Profile>) -> Result<()> {
    if !hub.devices.is_member(&id) {
        return Err(Failure::forbidden());
    }
    Ok(hub.devices.set_profile(&id, profile)?)
}

pub async fn activity(State(hub): Shared, Device(id): Device, Json(reports): Json<Vec<TransferReport>>) -> Result<()> {
    if !hub.devices.is_member(&id) {
        return Err(Failure::forbidden());
    }
    if reports.len() > MAX_REPORTS {
        return Err(Failure::new(StatusCode::PAYLOAD_TOO_LARGE, "tooMany"));
    }
    hub.activity.report(&id, reports, |id| hub.devices.name_of(id));
    Ok(())
}
