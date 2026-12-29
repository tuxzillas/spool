// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use tako::responder::Responder;

pub async fn hello() -> impl Responder {
    "hello from spool".into_response()
}
