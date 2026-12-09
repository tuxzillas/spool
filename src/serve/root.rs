use tako::responder::Responder;

pub async fn hello() -> impl Responder {
    "hello from spool".into_response()
}
