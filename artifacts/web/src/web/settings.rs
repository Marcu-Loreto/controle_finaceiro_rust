use super::*;
use crate::{chat::parse, dates, household, ledger, money};
use axum::extract::{Path, Query};
use transactions::{Opt, lookups, options};

type PrefRow = (bool, bool, bool, bool, bool, bool, i32, i32);
pub struct Member {
    pub id: Uuid,
    pub name: String,
    pub email: String,
    pub admin: bool,
}
pub struct Category {
    pub id: Uuid,
    pub name: String,
    pub kind: &'static str,
    pub archived: bool,
}
pub struct Wallet {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub opening: String,
    pub negative: bool,
}

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsTemplate {
    p: Page,
    me: Uuid,
    members: Vec<Member>,
    phones: Vec<(Uuid, String, String)>,
    categories: Vec<Category>,
    category_options: Vec<Opt>,
    member_options: Vec<Opt>,
    synonyms: Vec<(Uuid, String, String)>,
    wallets: Vec<Wallet>,
    bands: (i32, i32, i32, i32),
    prefs: [bool; 6],
    quiet: (i32, i32),
    notifications: Vec<(String, String)>,
    invite_link: String,
    phone_code: String,
    reset_link: String,
    instance: String,
    simulator: bool,
}

/// Segredos exibidos uma única vez, na resposta da ação que os criou.
#[derive(Default)]
struct Shown {
    invite_link: String,
    phone_code: String,
    reset_link: String,
}

async fn view(
    st: &AppState,
    house: &House,
    csrf: &Csrf,
    ok: &str,
    shown: Shown,
) -> Result<Response> {
    let hid = house.actor.household;
    let l = lookups(st, hid).await?;
    let members: Vec<(Uuid, String, String, String)> = sqlx::query_as("SELECT u.id,u.name,u.email,m.role FROM members m JOIN users u ON u.id=m.user_id WHERE m.household_id=$1 AND m.active ORDER BY u.name").bind(hid).fetch_all(&st.db).await?;
    // Números aparecem apenas para administradores ou o próprio dono.
    let phones: Vec<(Uuid, String, String)> = sqlx::query_as("SELECT l.id,u.name,l.phone FROM phone_links l JOIN users u ON u.id=l.user_id WHERE l.household_id=$1 AND l.revoked_at IS NULL AND ($2 OR l.user_id=$3) ORDER BY u.name")
        .bind(hid)
        .bind(house.admin)
        .bind(house.actor.user)
        .fetch_all(&st.db)
        .await?;
    let synonyms = sqlx::query_as("SELECT s.id,s.term,c.name FROM synonyms s JOIN categories c ON c.id=s.category_id WHERE s.household_id=$1 ORDER BY s.term").bind(hid).fetch_all(&st.db).await?;
    let wallets: Vec<(Uuid, String, String, i64)> = sqlx::query_as(
        "SELECT id,name,kind,opening_cents FROM wallets WHERE household_id=$1 ORDER BY kind,name",
    )
    .bind(hid)
    .fetch_all(&st.db)
    .await?;
    let bands = sqlx::query_as(
        "SELECT band_comfort,band_attention,band_alert,band_critical FROM households WHERE id=$1",
    )
    .bind(hid)
    .fetch_one(&st.db)
    .await?;
    let prefs: Option<PrefRow> = sqlx::query_as(
        "SELECT notify_limit,notify_due,notify_overdue,notify_deficit,weekly,monthly,quiet_start,quiet_end FROM preferences WHERE household_id=$1 AND user_id=$2",
    )
    .bind(hid)
    .bind(house.actor.user)
    .fetch_optional(&st.db)
    .await?;
    let p = prefs.unwrap_or((false, false, false, false, false, false, 22, 7));
    let notes: Vec<(chrono::DateTime<chrono::Utc>, String)> = sqlx::query_as("SELECT created_at,message FROM notifications WHERE household_id=$1 AND user_id=$2 ORDER BY created_at DESC LIMIT 15")
        .bind(hid)
        .bind(house.actor.user)
        .fetch_all(&st.db)
        .await?;
    render(SettingsTemplate {
        p: Page::new(house, csrf, "Configurações", "more", ok),
        me: house.actor.user,
        member_options: options(
            members.iter().map(|m| (m.0.to_string(), m.1.clone())),
            &house.actor.user.to_string(),
        ),
        members: members
            .into_iter()
            .map(|(id, name, email, role)| Member {
                id,
                name,
                email,
                admin: role == "admin",
            })
            .collect(),
        phones,
        category_options: options(
            l.categories
                .iter()
                .filter(|c| !c.3)
                .map(|c| (c.0.to_string(), c.1.clone())),
            "",
        ),
        categories: l
            .categories
            .into_iter()
            .map(|c| Category {
                id: c.0,
                name: c.1,
                kind: if c.2 == "income" {
                    "receita"
                } else {
                    "despesa"
                },
                archived: c.3,
            })
            .collect(),
        synonyms,
        wallets: wallets
            .into_iter()
            .map(|(id, name, kind, v)| Wallet {
                id,
                name,
                kind: match kind.as_str() {
                    "vr" => "VR",
                    "va" => "VA",
                    _ => "dinheiro",
                }
                .into(),
                opening: money::input(v.saturating_abs()),
                negative: v < 0,
            })
            .collect(),
        bands,
        prefs: [p.0, p.1, p.2, p.3, p.4, p.5],
        quiet: (p.6, p.7),
        notifications: notes
            .into_iter()
            .map(|(at, m)| {
                (
                    dates::br(
                        at.with_timezone(&chrono_tz::America::Sao_Paulo)
                            .date_naive(),
                    ),
                    m,
                )
            })
            .collect(),
        invite_link: shown.invite_link,
        phone_code: shown.phone_code,
        reset_link: shown.reset_link,
        instance: st.cfg.instance.clone(),
        simulator: st.cfg.simulator,
    })
}

pub async fn page(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Query(q): QueryMap,
) -> Result<Response> {
    view(&st, &house, &csrf, field(&q, "ok"), Shown::default()).await
}

fn name_field(f: &HashMap<String, String>, k: &str) -> Result<String> {
    let v = field(f, k);
    if v.is_empty() || v.chars().count() > 40 {
        return Err(AppError::invalid("Informe um nome de até 40 caracteres."));
    }
    Ok(v.to_string())
}

/// Todas as ações de configuração. Ações sensíveis exigem administrador.
pub async fn action(
    State(st): State<AppState>,
    house: House,
    Extension(csrf): Extension<Csrf>,
    Path(action): Path<String>,
    axum::Form(f): FormMap,
) -> Result<Response> {
    let a = house.actor;
    let hid = a.household;
    let admin_only = matches!(
        action.as_str(),
        "invite"
            | "member"
            | "phone"
            | "revoke-phone"
            | "bands"
            | "wallet"
            | "new-wallet"
            | "revoke-invites"
            | "house"
            | "password-reset"
    );
    if admin_only {
        household::require_admin(&mut *st.db.acquire().await?, a).await?;
    }
    let done = |code: &str| Redirect::to(&format!("/settings?ok={code}")).into_response();
    Ok(match action.as_str() {
        "invite" => {
            let token = household::create_invite(&st.db, a, field(&f, "role")).await?;
            let shown = Shown {
                invite_link: format!("{}/join#{token}", st.cfg.app_base_url),
                ..Shown::default()
            };
            view(&st, &house, &csrf, "salvo", shown).await?
        }
        "revoke-invites" => {
            sqlx::query("UPDATE invites SET revoked_at=now() WHERE household_id=$1 AND used_at IS NULL AND revoked_at IS NULL").bind(hid).execute(&st.db).await?;
            done("revogado")
        }
        "member" => {
            let target = uuid_field(&f, "user").ok_or(AppError::NotFound)?;
            let role = Some(field(&f, "role")).filter(|r| *r != "remove");
            household::set_member(&st.db, a, target, role).await?;
            done("salvo")
        }
        "password-reset" => {
            let target = uuid_field(&f, "user").ok_or(AppError::NotFound)?;
            let token = household::create_password_reset(&st.db, a, target).await?;
            let shown = Shown {
                reset_link: format!("{}/reset#{token}", st.cfg.app_base_url),
                ..Shown::default()
            };
            view(&st, &house, &csrf, "", shown).await?
        }
        "phone" => {
            let member = uuid_field(&f, "user").ok_or(AppError::NotFound)?;
            let code = household::create_phone_challenge(
                &st.db,
                a,
                member,
                &st.cfg.instance,
                field(&f, "phone"),
            )
            .await?;
            let shown = Shown {
                phone_code: code,
                ..Shown::default()
            };
            view(&st, &house, &csrf, "", shown).await?
        }
        "revoke-phone" => {
            household::revoke_phone(&st.db, a, uuid_field(&f, "id").ok_or(AppError::NotFound)?)
                .await?;
            done("revogado")
        }
        _ => {
            let mut tx = st.db.begin().await?;
            let id = uuid_field(&f, "id");
            let affected = match action.as_str() {
                "house" => {
                    sqlx::query("UPDATE households SET name=$2 WHERE id=$1")
                        .bind(hid)
                        .bind(name_field(&f, "name")?)
                        .execute(&mut *tx)
                        .await?
                }
                "category" => {
                    sqlx::query(
                        "INSERT INTO categories (id,household_id,kind,name) VALUES ($1,$2,$3,$4)",
                    )
                    .bind(Uuid::new_v4())
                    .bind(hid)
                    .bind(if field(&f, "kind") == "income" {
                        "income"
                    } else {
                        "expense"
                    })
                    .bind(name_field(&f, "name")?.to_lowercase())
                    .execute(&mut *tx)
                    .await?
                }
                "rename-category" => {
                    sqlx::query("UPDATE categories SET name=$3 WHERE household_id=$1 AND id=$2")
                        .bind(hid)
                        .bind(id)
                        .bind(name_field(&f, "name")?.to_lowercase())
                        .execute(&mut *tx)
                        .await?
                }
                "archive-category" => sqlx::query(
                    "UPDATE categories SET archived = NOT archived WHERE household_id=$1 AND id=$2",
                )
                .bind(hid)
                .bind(id)
                .execute(&mut *tx)
                .await?,
                "synonym" => {
                    let term = parse::normalize(&name_field(&f, "term")?);
                    if term.is_empty() || term.chars().all(|c| c.is_ascii_digit()) {
                        return Err(AppError::invalid("Informe uma palavra ou expressão."));
                    }
                    sqlx::query("INSERT INTO synonyms (id,household_id,term,category_id) VALUES ($1,$2,$3,$4) ON CONFLICT (household_id,term) DO UPDATE SET category_id=$4")
                        .bind(Uuid::new_v4())
                        .bind(hid)
                        .bind(term)
                        .bind(uuid_field(&f, "category"))
                        .execute(&mut *tx)
                        .await?
                }
                "delete-synonym" => {
                    sqlx::query("DELETE FROM synonyms WHERE household_id=$1 AND id=$2")
                        .bind(hid)
                        .bind(id)
                        .execute(&mut *tx)
                        .await?
                }
                "bands" => {
                    let n = |k| {
                        field(&f, k)
                            .parse::<i32>()
                            .map_err(|_| AppError::invalid("Informe percentuais inteiros."))
                    };
                    sqlx::query("UPDATE households SET band_comfort=$2,band_attention=$3,band_alert=$4,band_critical=$5 WHERE id=$1")
                        .bind(hid)
                        .bind(n("comfort")?)
                        .bind(n("attention")?)
                        .bind(n("alert")?)
                        .bind(n("critical")?)
                        .execute(&mut *tx)
                        .await?
                }
                "wallet" => {
                    let raw = field(&f, "opening");
                    let (neg, raw) = raw.strip_prefix('-').map_or((false, raw), |r| (true, r));
                    let neg = neg || f.contains_key("negative");
                    let v = money::parse(raw)
                        .ok_or_else(|| AppError::invalid("Saldo inicial inválido."))?;
                    sqlx::query(
                        "UPDATE wallets SET opening_cents=$3 WHERE household_id=$1 AND id=$2",
                    )
                    .bind(hid)
                    .bind(id)
                    .bind(if neg { -v } else { v })
                    .execute(&mut *tx)
                    .await?
                }
                "new-wallet" => {
                    sqlx::query(
                        "INSERT INTO wallets (id,household_id,kind,name) VALUES ($1,$2,'cash',$3)",
                    )
                    .bind(Uuid::new_v4())
                    .bind(hid)
                    .bind(name_field(&f, "name")?)
                    .execute(&mut *tx)
                    .await?
                }
                "preferences" => {
                    let on = |k| f.contains_key(k);
                    let hour = |k, d| {
                        field(&f, k)
                            .parse::<i32>()
                            .ok()
                            .filter(|h| (0..24).contains(h))
                            .unwrap_or(d)
                    };
                    sqlx::query(
                        "INSERT INTO preferences (household_id,user_id,notify_limit,notify_due,notify_overdue,notify_deficit,weekly,monthly,quiet_start,quiet_end)
                         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT (household_id,user_id) DO UPDATE SET
                         notify_limit=$3,notify_due=$4,notify_overdue=$5,notify_deficit=$6,weekly=$7,monthly=$8,quiet_start=$9,quiet_end=$10",
                    )
                    .bind(hid)
                    .bind(a.user)
                    .bind(on("limit"))
                    .bind(on("due"))
                    .bind(on("overdue"))
                    .bind(on("deficit"))
                    .bind(on("weekly"))
                    .bind(on("monthly"))
                    .bind(hour("quiet_start", 22))
                    .bind(hour("quiet_end", 7))
                    .execute(&mut *tx)
                    .await?
                }
                _ => return Err(AppError::NotFound),
            };
            if affected.rows_affected() == 0 {
                return Err(AppError::NotFound);
            }
            ledger::audit(&mut tx, a, "settings", id, &action, serde_json::json!({})).await?;
            tx.commit().await?;
            done("salvo")
        }
    })
}
