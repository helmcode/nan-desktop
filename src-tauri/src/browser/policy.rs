//! Browser approval policy (pure, unit-tested). See SECURITY.md, "In-app
//! browser", for the user-facing description.
//!
//! 1. **Sites.** The agent works on a site (host, `www.` ignored) only
//!    after it is approved for the conversation. Using a public site runs
//!    at every permission level (re-evaluated on every action, never
//!    remembered); a local-network address or a site on the always-ask
//!    list (D09) asks at every level, and a yes is remembered for that
//!    conversation (until the app restarts or the account changes).
//! 2. **Secrets are never typed by the agent.** Password, verification
//!    code and payment-card fields are blocked for `browser_type` at every
//!    level: the user fills them in themselves in the visible window.
//! 3. **Logins and payments always ask.** Submitting a form with a password
//!    or payment field, or pressing a control whose label reads like a
//!    payment / purchase / sign-in, shows a card EVERY time, at every
//!    level and on an approved site.
//!
//! The facts come from the page and are untrusted: a hostile page can hide
//! that a field is a password. These rules add friction for honest pages
//! (the common case: the user's own bank, shop or email), they do not make
//! a hostile page safe. Isolation does that (SECURITY.md).

use super::page::{Description, FieldFacts};

/// What a field is, for the typing rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldClass {
    Normal,
    Password,
    OneTimeCode,
    Payment,
}

fn words(facts: &FieldFacts) -> String {
    format!("{} {} {}", facts.name, facts.id_attr, facts.label).to_lowercase()
}

fn has_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

const OTP_WORDS: &[&str] = &[
    "one-time",
    "one_time",
    "onetime",
    "otp",
    "2fa",
    "mfa",
    "totp",
    "verification code",
    "verification_code",
    "verificationcode",
    "security code",
    "código de verificación",
    "codigo de verificacion",
    "código de seguridad",
];

const PAYMENT_WORDS: &[&str] = &[
    "card number",
    "cardnumber",
    "card_number",
    "card-number",
    "ccnum",
    "cc-num",
    "cc_num",
    "creditcard",
    "credit card",
    "cvv",
    "cvc",
    "csc",
    "expiry",
    "expiration",
    "exp-date",
    "exp_date",
    "iban",
    "número de tarjeta",
    "numero de tarjeta",
    "tarjeta",
    "caducidad",
];

const PASSWORD_WORDS: &[&str] = &["password", "passwd", "contraseña", "contrasena", "passcode"];

/// Classify a field from what the page says about it. Only text inputs
/// can be sensitive; buttons and links are always `Normal` here.
pub fn classify_field(facts: &FieldFacts) -> FieldClass {
    let tag = facts.tag.as_str();
    let kind = facts.kind.as_str();
    if !matches!(tag, "input" | "textarea") {
        return FieldClass::Normal;
    }
    if tag == "input"
        && matches!(
            kind,
            "submit" | "button" | "reset" | "image" | "checkbox" | "radio" | "hidden" | "file"
        )
    {
        return FieldClass::Normal;
    }
    let autocomplete = facts.autocomplete.as_str();
    if kind == "password"
        || autocomplete.contains("current-password")
        || autocomplete.contains("new-password")
    {
        return FieldClass::Password;
    }
    if autocomplete.contains("one-time-code") {
        return FieldClass::OneTimeCode;
    }
    if autocomplete
        .split_whitespace()
        .any(|t| t.starts_with("cc-"))
    {
        return FieldClass::Payment;
    }
    let words = words(facts);
    if has_any(&words, PASSWORD_WORDS) {
        return FieldClass::Password;
    }
    if has_any(&words, OTP_WORDS) {
        return FieldClass::OneTimeCode;
    }
    if has_any(&words, PAYMENT_WORDS) {
        return FieldClass::Payment;
    }
    FieldClass::Normal
}

/// Whether the element is an embedded frame (or plugin content). The page
/// scripts run only in the top frame, so such an element is opaque: its
/// label says nothing about the button drawn inside it, and a click at a
/// point would land there unjudged. The core never acts on one. Pure.
pub fn is_embedded_frame(field: &FieldFacts) -> bool {
    matches!(field.tag.as_str(), "iframe" | "frame" | "object" | "embed")
}

/// Why a click or a submit needs the user every time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sensitive {
    Login,
    Payment,
    /// Sends or publishes something (D11).
    SendOrPublish,
    /// Deletes something (D11). Never allowed in a chat.
    Delete,
}

const PAY_LABELS: &[&str] = &[
    "pay",
    "buy",
    "checkout",
    "check out",
    "place order",
    "submit order",
    "complete order",
    "confirm order",
    "order now",
    "place your order",
    "submit your order",
    "complete your order",
    "confirm your order",
    "submit payment",
    "complete payment",
    "confirm payment",
    "make payment",
    "purchase",
    "subscribe",
    "donate",
    "pagar",
    "comprar",
    "finalizar compra",
    "tramitar pedido",
    "realizar pedido",
    "confirmar pedido",
    "confirmar compra",
    "confirmar pago",
    "hacer pedido",
    "enviar pedido",
    "completar pedido",
    "completar compra",
    "finalizar pedido",
    "pedir ahora",
    "realizar pago",
    "suscribir",
    "suscribirse",
    "suscríbete",
    "donar",
    "transferir",
    "transfer",
    "send money",
    "enviar dinero",
];

const LOGIN_LABELS: &[&str] = &[
    "sign in",
    "signin",
    "sign on",
    "log in",
    "login",
    "iniciar sesión",
    "iniciar sesion",
    "acceder",
    "entrar",
];

/// Labels that send or publish (D11), es/en.
const SEND_LABELS: &[&str] = &[
    "send", "submit", "enviar", "publish", "publicar", "post", "tweet",
];

/// Labels that delete (D11), es/en.
const DELETE_LABELS: &[&str] = &["delete", "eliminar", "borrar", "suprimir"];

/// Whether a label sends, publishes or deletes (D11). A label that does
/// both is a delete (the stricter one). Pure.
fn irreversible(label: &str) -> Option<Sensitive> {
    if label_says(label, DELETE_LABELS) {
        Some(Sensitive::Delete)
    } else if label_says(label, SEND_LABELS) {
        Some(Sensitive::SendOrPublish)
    } else {
        None
    }
}

/// Whole-word phrase match (`pay` matches "Pay now", not "Display").
fn label_says(label: &str, needles: &[&str]) -> bool {
    // Short labels only: a paragraph that mentions "pay" is not a button.
    if label.chars().count() > 60 {
        return false;
    }
    let normalized = |text: &str| {
        let words: Vec<String> = text
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect();
        format!(" {} ", words.join(" "))
    };
    let label = normalized(label);
    needles
        .iter()
        .any(|needle| label.contains(&normalized(needle)))
}

/// Does acting on `element` submit a login or a payment? `submits` is
/// whether the action submits a form (a submit control is clicked, or
/// `browser_type` with `submit: true`).
pub fn sensitive_action(description: &Description, submits: bool) -> Option<Sensitive> {
    let form_classes: Vec<FieldClass> =
        description.form_fields.iter().map(classify_field).collect();
    if submits {
        if form_classes.contains(&FieldClass::Payment) {
            return Some(Sensitive::Payment);
        }
        if form_classes
            .iter()
            .any(|c| matches!(c, FieldClass::Password | FieldClass::OneTimeCode))
        {
            return Some(Sensitive::Login);
        }
    }
    // A button/link that reads like a purchase asks even outside a form
    // (one-click checkouts are plain buttons wired with scripts).
    let label = &description.field.label;
    if label_says(label, PAY_LABELS) {
        return Some(Sensitive::Payment);
    }
    // A sign-in button on a page with a password field asks even when it
    // is not a form submit (sign-in buttons wired with scripts).
    if (submits || description.page_has_password) && label_says(label, LOGIN_LABELS) {
        return Some(Sensitive::Login);
    }
    // Typing with `submit` presses the form's submit control: what that
    // control says counts as if it was clicked.
    let control = (submits && !description.is_submit).then_some(description.submit_label.as_str());
    if control.is_some_and(|control| label_says(control, PAY_LABELS)) {
        return Some(Sensitive::Payment);
    }
    if control.is_some_and(|control| label_says(control, LOGIN_LABELS)) {
        return Some(Sensitive::Login);
    }
    // Sending, publishing and deleting cannot be undone (D11). A delete on
    // either the field or the control it presses is a delete.
    let on_field = irreversible(label);
    let on_control = control.and_then(irreversible);
    if on_field == Some(Sensitive::Delete) || on_control == Some(Sensitive::Delete) {
        return Some(Sensitive::Delete);
    }
    on_field.or(on_control)
}

/// The verdict for one action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Go ahead.
    Run,
    /// Never: the user must do it themselves.
    Block(FieldClass),
}

/// The typing rule, checked before anything else for `browser_type`.
pub fn typing_gate(field: &FieldFacts) -> Gate {
    match classify_field(field) {
        FieldClass::Normal => Gate::Run,
        class => Gate::Block(class),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(tag: &str, kind: &str) -> FieldFacts {
        FieldFacts {
            tag: tag.into(),
            kind: kind.into(),
            ..FieldFacts::default()
        }
    }

    fn named(tag: &str, kind: &str, name: &str, label: &str) -> FieldFacts {
        FieldFacts {
            name: name.into(),
            label: label.into(),
            ..field(tag, kind)
        }
    }

    #[test]
    fn frames_and_plugin_content_are_embedded_frames() {
        for tag in ["iframe", "frame", "object", "embed"] {
            assert!(is_embedded_frame(&field(tag, "")), "{tag}");
        }
        for tag in ["button", "a", "div", "canvas", "input", "img"] {
            assert!(!is_embedded_frame(&field(tag, "")), "{tag}");
        }
    }

    #[test]
    fn passwords_codes_and_cards_are_recognised() {
        assert_eq!(
            classify_field(&field("input", "password")),
            FieldClass::Password
        );
        let auto = |value: &str| FieldFacts {
            autocomplete: value.into(),
            ..field("input", "text")
        };
        assert_eq!(
            classify_field(&auto("current-password")),
            FieldClass::Password
        );
        assert_eq!(
            classify_field(&auto("section-a new-password")),
            FieldClass::Password
        );
        assert_eq!(
            classify_field(&auto("one-time-code")),
            FieldClass::OneTimeCode
        );
        assert_eq!(classify_field(&auto("cc-number")), FieldClass::Payment);
        assert_eq!(classify_field(&auto("billing cc-csc")), FieldClass::Payment);
        assert_eq!(
            classify_field(&named("input", "text", "cardnumber", "")),
            FieldClass::Payment
        );
        assert_eq!(
            classify_field(&named("input", "tel", "", "CVV")),
            FieldClass::Payment
        );
        assert_eq!(
            classify_field(&named("input", "text", "", "Número de tarjeta")),
            FieldClass::Payment
        );
        assert_eq!(
            classify_field(&named("input", "text", "otp", "")),
            FieldClass::OneTimeCode
        );
        assert_eq!(
            classify_field(&named("input", "text", "", "Contraseña")),
            FieldClass::Password
        );
    }

    #[test]
    fn ordinary_fields_and_controls_are_normal() {
        for facts in [
            named("input", "email", "email", "Correo"),
            named("input", "search", "q", "Buscar"),
            named("textarea", "", "message", "Mensaje"),
            field("input", "checkbox"),
            named("button", "submit", "", "Password reset"),
            named("a", "", "", "Forgot your password?"),
            named("input", "submit", "", "Contraseña"),
        ] {
            assert_eq!(classify_field(&facts), FieldClass::Normal, "{facts:?}");
        }
    }

    #[test]
    fn the_agent_never_types_secrets_in_any_mode() {
        assert_eq!(
            typing_gate(&field("input", "password")),
            Gate::Block(FieldClass::Password)
        );
        assert_eq!(
            typing_gate(&named("input", "text", "cc-cvc", "")),
            Gate::Block(FieldClass::Payment)
        );
        assert_eq!(
            typing_gate(&named("input", "text", "city", "Ciudad")),
            Gate::Run
        );
    }

    fn description(label: &str, is_submit: bool, form: Vec<FieldFacts>) -> Description {
        Description {
            field: named("button", "submit", "", label),
            in_form: !form.is_empty(),
            is_submit,
            form_fields: form,
            ..Description::default()
        }
    }

    #[test]
    fn submitting_a_login_or_payment_form_always_asks() {
        let login = description(
            "Continue",
            true,
            vec![field("input", "email"), field("input", "password")],
        );
        assert_eq!(sensitive_action(&login, true), Some(Sensitive::Login));
        let card = description(
            "Continue",
            true,
            vec![FieldFacts {
                autocomplete: "cc-number".into(),
                ..field("input", "text")
            }],
        );
        assert_eq!(sensitive_action(&card, true), Some(Sensitive::Payment));
        // Same forms, but the action does not submit (e.g. a "show
        // password" toggle): no prompt.
        assert_eq!(sensitive_action(&login, false), None);
    }

    #[test]
    fn purchase_buttons_ask_even_outside_a_form() {
        for label in [
            "Pay now",
            "Comprar ahora",
            "Finalizar compra",
            "Place order",
            "Suscribirse",
        ] {
            assert_eq!(
                sensitive_action(&description(label, false, vec![]), false),
                Some(Sensitive::Payment),
                "{label}"
            );
        }
        // A sign-in LINK that only opens the login page does not ask...
        assert_eq!(
            sensitive_action(&description("Iniciar sesión", false, vec![]), false),
            None
        );
        // ...but submitting with that label does.
        assert_eq!(
            sensitive_action(
                &description("Iniciar sesión", true, vec![field("input", "email")]),
                true
            ),
            Some(Sensitive::Login)
        );
        // A scripted sign-in button on a page with a password field asks.
        let scripted = Description {
            page_has_password: true,
            ..description("Sign in", false, vec![])
        };
        assert_eq!(sensitive_action(&scripted, false), Some(Sensitive::Login));
        // Plain search submit: no prompt.
        assert_eq!(
            sensitive_action(
                &description("Buscar", true, vec![field("input", "search")]),
                true
            ),
            None
        );
        // Whole words only.
        assert_eq!(
            sensitive_action(&description("Display options", false, vec![]), false),
            None
        );
        // Long text that mentions paying is not a button label.
        let long = "Read our guide about how to pay less for your electricity bill this winter";
        assert_eq!(
            sensitive_action(&description(long, false, vec![]), false),
            None
        );
    }

    #[test]
    fn send_publish_and_delete_are_sensitive() {
        for (label, expected) in [
            ("Send", Sensitive::SendOrPublish),
            ("Send message", Sensitive::SendOrPublish),
            ("Enviar", Sensitive::SendOrPublish),
            ("Publicar", Sensitive::SendOrPublish),
            ("Publish", Sensitive::SendOrPublish),
            ("Post", Sensitive::SendOrPublish),
            ("Delete", Sensitive::Delete),
            ("Eliminar", Sensitive::Delete),
            ("Borrar cuenta", Sensitive::Delete),
        ] {
            let button = description(label, false, vec![]);
            assert_eq!(sensitive_action(&button, false), Some(expected), "{label}");
        }
        // Whole words only, and not a paragraph.
        for label in ["Sender details", "Deleted items", "Repost policy"] {
            assert_eq!(
                sensitive_action(&description(label, false, vec![]), false),
                None,
                "{label}"
            );
        }
    }

    #[test]
    fn typing_with_submit_asks_when_its_form_sends_publishes_or_deletes() {
        // `browser_type` with `submit: true` presses the form's submit
        // control: what that control says decides, not the text field.
        let message = |submit_label: &str| Description {
            field: named("textarea", "textarea", "", "Message"),
            in_form: true,
            submit_label: submit_label.into(),
            ..Description::default()
        };
        for (label, expected) in [
            ("Send", Sensitive::SendOrPublish),
            ("Publicar", Sensitive::SendOrPublish),
            ("compose_send", Sensitive::SendOrPublish),
            ("/comments/delete", Sensitive::Delete),
        ] {
            assert_eq!(
                sensitive_action(&message(label), true),
                Some(expected),
                "{label}"
            );
        }
        assert_eq!(
            sensitive_action(&message("Pay now"), true),
            Some(Sensitive::Payment)
        );
        // Typing without submitting, a form that searches, or no form.
        assert_eq!(sensitive_action(&message("Send"), false), None);
        assert_eq!(sensitive_action(&message("Search"), true), None);
        assert_eq!(sensitive_action(&message(""), true), None);
        // A clicked submit control is what it says, whatever the form's
        // default control is.
        let save = Description {
            submit_label: "Send".into(),
            ..description("Save draft", true, vec![field("input", "text")])
        };
        assert_eq!(sensitive_action(&save, true), None);
    }

    #[test]
    fn order_buttons_are_payments() {
        for label in [
            "Submit order",
            "Complete order",
            "Confirm order",
            "Order now",
            "Place your order",
            "Submit your order",
            "Submit payment",
            "Confirm payment",
            "Hacer pedido",
            "Enviar pedido",
            "Completar compra",
            "Completar pedido",
            "Finalizar pedido",
            "Pedir ahora",
            "Realizar pago",
        ] {
            let button = description(label, false, vec![]);
            assert_eq!(
                sensitive_action(&button, false),
                Some(Sensitive::Payment),
                "{label}"
            );
            assert_eq!(
                sensitive_action(&button, false),
                Some(Sensitive::Payment),
                "{label}"
            );
        }
        // Sorting and listing orders is not ordering.
        for label in [
            "Order by",
            "Sort order",
            "My orders",
            "Pedidos",
            "Ver pedido",
            "Historial de pedidos",
            "Payment methods",
        ] {
            assert_eq!(
                sensitive_action(&description(label, false, vec![]), false),
                None,
                "{label}"
            );
        }
    }

    #[test]
    fn submit_is_a_send() {
        for label in ["Submit", "Submit form", "Submit application"] {
            let button = description(label, true, vec![field("input", "text")]);
            assert_eq!(
                sensitive_action(&button, true),
                Some(Sensitive::SendOrPublish),
                "{label}"
            );
        }
        // Typing with `submit` into a form whose control says "Submit".
        let message = Description {
            field: named("textarea", "textarea", "", "Message"),
            in_form: true,
            submit_label: "Submit".into(),
            ..Description::default()
        };
        assert_eq!(
            sensitive_action(&message, true),
            Some(Sensitive::SendOrPublish)
        );
        // ...but a control that submits an order is a payment at every level.
        let order = Description {
            submit_label: "Submit order".into(),
            ..message
        };
        assert_eq!(sensitive_action(&order, true), Some(Sensitive::Payment));
        // Whole words only.
        for label in ["Submitted items", "Submission guidelines"] {
            assert_eq!(
                sensitive_action(&description(label, false, vec![]), false),
                None,
                "{label}"
            );
        }
    }

    #[test]
    fn login_and_payment_win_over_a_send_label() {
        let pay = description("Pay now", false, vec![]);
        assert_eq!(sensitive_action(&pay, false), Some(Sensitive::Payment));
        let login = description("Send", true, vec![field("input", "password")]);
        assert_eq!(
            sensitive_action(&login, true),
            Some(Sensitive::Login),
            "a login form wins over its send-like label"
        );
    }

    #[test]
    fn a_field_that_reads_like_send_is_a_delete_when_its_control_deletes() {
        let form = |field_label: &str, submit_label: &str| Description {
            field: named("textarea", "textarea", "", field_label),
            in_form: true,
            submit_label: submit_label.into(),
            ..Description::default()
        };
        assert_eq!(
            sensitive_action(&form("Send message", "Delete"), true),
            Some(Sensitive::Delete)
        );
        assert_eq!(
            sensitive_action(&form("Delete note", "Send"), true),
            Some(Sensitive::Delete)
        );
        assert_eq!(
            sensitive_action(&form("Send message", "Pay now"), true),
            Some(Sensitive::Payment)
        );
        // A control that signs in is a login, with no password field anywhere.
        assert_eq!(
            sensitive_action(&form("Email", "Sign in"), true),
            Some(Sensitive::Login)
        );
        assert_eq!(
            sensitive_action(&form("Send message", "Iniciar sesión"), true),
            Some(Sensitive::Login)
        );
        assert_eq!(
            sensitive_action(&form("Send message", "Send"), true),
            Some(Sensitive::SendOrPublish)
        );
        // Not submitting: only the field counts.
        assert_eq!(
            sensitive_action(&form("Send message", "Delete"), false),
            Some(Sensitive::SendOrPublish)
        );
    }

    #[test]
    fn deleting_and_sending_are_told_apart_and_a_label_that_does_both_is_a_delete() {
        for label in [
            "Delete",
            "Eliminar",
            "Borrar",
            "Suprimir",
            "Delete and send",
        ] {
            assert_eq!(
                sensitive_action(&description(label, false, vec![]), false),
                Some(Sensitive::Delete),
                "{label}"
            );
        }
        for label in ["Send", "Enviar", "Publish", "Publicar", "Post", "Tweet"] {
            assert_eq!(
                sensitive_action(&description(label, false, vec![]), false),
                Some(Sensitive::SendOrPublish),
                "{label}"
            );
        }
    }
}
