//! Contas, casas, membros, convites e vínculo de telefone.
use crate::{
    error::{AppError, Result},
    ledger::{Actor, audit},
};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use rand::{Rng, RngCore, rngs::OsRng};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

pub const EXPENSE_CATEGORIES: [&str; 18] = [
    "água",
    "luz",
    "aluguel",
    "gasolina",
    "lanche",
    "refeição",
    "supermercado",
    "internet",
    "celular",
    "gás",
    "condomínio",
    "saúde",
    "farmácia",
    "transporte",
    "lazer",
    "educação",
    "assinaturas",
    "outros",
];
pub const INCOME_CATEGORIES: [&str; 7] = [
    "salário",
    "pró-labore",
    "serviços",
    "aposentadoria",
    "rendimentos",
    "bônus",
    "outras",
];

pub fn random_token() -> String {
    let mut b = [0u8; 32];
    OsRng.fill_bytes(&mut b);
    hex::encode(b)
}
pub fn sha(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

async fn hash_password(password: String) -> Result<String> {
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
    })
    .await
    .map_err(anyhow::Error::from)?
    .map_err(|e| AppError::Internal(anyhow::anyhow!("argon2: {e}")))
}

async fn verify_password(password: String, hash: String) -> Result<bool> {
    Ok(tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash).is_ok_and(|h| {
            Argon2::default()
                .verify_password(password.as_bytes(), &h)
                .is_ok()
        })
    })
    .await
    .map_err(anyhow::Error::from)?)
}

fn check_password(password: &str) -> Result<()> {
    if password.len() < 10 || password.len() > 200 {
        return Err(AppError::invalid(
            "A senha precisa ter ao menos 10 caracteres.",
        ));
    }
    Ok(())
}

pub async fn register(db: &PgPool, name: &str, email: &str, password: &str) -> Result<Uuid> {
    let (name, email) = (name.trim(), email.trim().to_lowercase());
    if name.is_empty() || name.len() > 80 || !email.contains('@') || email.len() > 200 {
        return Err(AppError::invalid("Informe nome e e-mail válidos."));
    }
    check_password(password)?;
    let id = Uuid::new_v4();
    let hash = hash_password(password.to_string()).await?;
    let res = sqlx::query("INSERT INTO users (id,email,name,password_hash) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING")
        .bind(id)
        .bind(&email)
        .bind(name)
        .bind(hash)
        .execute(db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::invalid(
            "Não foi possível cadastrar com este e-mail.",
        ));
    }
    Ok(id)
}

/// Limita tentativas por chave (e-mail e origem) numa janela de 15 minutos.
pub async fn rate_limit(db: &PgPool, key: &str, max: i64) -> Result<()> {
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM login_attempts WHERE key=$1 AND at > now() - interval '15 minutes'",
    )
    .bind(key)
    .fetch_one(db)
    .await?;
    if n >= max {
        return Err(AppError::TooMany);
    }
    Ok(())
}
pub async fn record_attempt(db: &PgPool, key: &str) -> Result<()> {
    sqlx::query("INSERT INTO login_attempts (key) VALUES ($1)")
        .bind(key)
        .execute(db)
        .await?;
    Ok(())
}

/// Retorna o usuário e o hash conferido, para a sessão só nascer se a senha não mudou no meio.
pub async fn authenticate(
    db: &PgPool,
    email: &str,
    password: &str,
    origin: &str,
) -> Result<(Uuid, String)> {
    let email = email.trim().to_lowercase();
    let (by_mail, by_origin) = (
        format!("login:{}", sha(&email)),
        format!("login-ip:{}", sha(origin)),
    );
    rate_limit(db, &by_mail, 5).await?;
    rate_limit(db, &by_origin, 50).await?;
    let row: Option<(Uuid, String)> =
        sqlx::query_as("SELECT id,password_hash FROM users WHERE lower(email)=$1")
            .bind(&email)
            .fetch_optional(db)
            .await?;
    if let Some((id, hash)) = row {
        if verify_password(password.to_string(), hash.clone()).await? {
            sqlx::query("DELETE FROM login_attempts WHERE key=$1")
                .bind(&by_mail)
                .execute(db)
                .await?;
            return Ok((id, hash));
        }
    }
    record_attempt(db, &by_mail).await?;
    record_attempt(db, &by_origin).await?;
    Err(AppError::invalid("E-mail ou senha incorretos."))
}

/// Grava a nova senha e encerra sessões (menos `keep`), links pendentes e bloqueio de login.
async fn replace_password(
    conn: &mut PgConnection,
    user: Uuid,
    hash: &str,
    keep: Option<&str>,
) -> Result<()> {
    let email: String =
        sqlx::query_scalar("UPDATE users SET password_hash=$2 WHERE id=$1 RETURNING lower(email)")
            .bind(user)
            .bind(hash)
            .fetch_one(&mut *conn)
            .await?;
    sqlx::query("DELETE FROM sessions WHERE user_id=$1 AND token_hash IS DISTINCT FROM $2")
        .bind(user)
        .bind(keep)
        .execute(&mut *conn)
        .await?;
    sqlx::query("UPDATE password_resets SET used_at=now() WHERE user_id=$1 AND used_at IS NULL")
        .bind(user)
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM login_attempts WHERE key=$1")
        .bind(format!("login:{}", sha(&email)))
        .execute(conn)
        .await?;
    Ok(())
}

/// Troca pelo próprio usuário: exige a senha atual e mantém somente a sessão em uso.
pub async fn change_password(
    db: &PgPool,
    user: Uuid,
    session_hash: &str,
    current: &str,
    new: &str,
) -> Result<()> {
    let key = format!("password:{user}");
    rate_limit(db, &key, 5).await?;
    let old: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id=$1")
        .bind(user)
        .fetch_one(db)
        .await?;
    if !verify_password(current.to_string(), old.clone()).await? {
        record_attempt(db, &key).await?;
        return Err(AppError::invalid("Senha atual incorreta."));
    }
    check_password(new)?;
    let hash = hash_password(new.to_string()).await?;
    let mut tx = db.begin().await?;
    // Outra troca ou redefinição concluída nesse intervalo tem precedência.
    let unchanged: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM users WHERE id=$1 AND password_hash=$2 FOR UPDATE")
            .bind(user)
            .bind(old)
            .fetch_optional(&mut *tx)
            .await?;
    if unchanged.is_none() {
        return Err(AppError::invalid("Senha atual incorreta."));
    }
    replace_password(&mut tx, user, &hash, Some(session_hash)).await?;
    tx.commit().await?;
    Ok(())
}

/// Um administrador só redefine a senha de quem participa apenas de casas que ele administra;
/// do contrário o link daria acesso a dados de outra casa.
async fn can_reset(conn: &mut PgConnection, a: Actor, target: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT $2 <> $3
           AND EXISTS (SELECT 1 FROM members WHERE household_id=$1 AND user_id=$2 AND role='admin' AND active)
           AND EXISTS (SELECT 1 FROM members WHERE household_id=$1 AND user_id=$3 AND active)
           AND NOT EXISTS (SELECT 1 FROM members t WHERE t.user_id=$3 AND t.active AND NOT EXISTS
             (SELECT 1 FROM members m WHERE m.household_id=t.household_id AND m.user_id=$2 AND m.role='admin' AND m.active))",
    )
    .bind(a.household)
    .bind(a.user)
    .bind(target)
    .fetch_one(conn)
    .await?)
}

const RESET_MINUTES: i32 = 60;

async fn insert_reset(conn: &mut PgConnection, user: Uuid, by: Option<Actor>) -> Result<String> {
    let token = random_token();
    // Só o link mais recente vale.
    sqlx::query("UPDATE password_resets SET used_at=now() WHERE user_id=$1 AND used_at IS NULL")
        .bind(user)
        .execute(&mut *conn)
        .await?;
    sqlx::query("INSERT INTO password_resets (token_hash,user_id,created_by,household_id,expires_at) VALUES ($1,$2,$3,$4,now() + make_interval(mins => $5))")
        .bind(sha(&token))
        .bind(user)
        .bind(by.map(|a| a.user))
        .bind(by.map(|a| a.household))
        .bind(RESET_MINUTES)
        .execute(conn)
        .await?;
    Ok(token)
}

/// Link para um membro da casa, entregue pessoalmente pelo administrador.
pub async fn create_password_reset(db: &PgPool, a: Actor, target: Uuid) -> Result<String> {
    let mut tx = db.begin().await?;
    require_admin(&mut tx, a).await?;
    role(&mut tx, a.household, target)
        .await
        .map_err(|_| AppError::NotFound)?;
    if !can_reset(&mut tx, a, target).await? {
        return Err(AppError::invalid(
            "Não é possível gerar o link para esta conta por aqui. Peça a quem opera o sistema.",
        ));
    }
    let token = insert_reset(&mut tx, target, Some(a)).await?;
    audit(
        &mut tx,
        a,
        "member",
        Some(target),
        "link de nova senha criado",
        serde_json::json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(token)
}

/// Uso exclusivo de quem opera o sistema (linha de comando), nunca de uma rota web.
pub async fn operator_password_reset(db: &PgPool, email: &str) -> Result<String> {
    let mut tx = db.begin().await?;
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE lower(email)=$1 FOR UPDATE")
        .bind(email.trim().to_lowercase())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
    let token = insert_reset(&mut tx, user, None).await?;
    tx.commit().await?;
    Ok(token)
}

/// Consome o link e define a senha; todas as sessões da conta são encerradas.
pub async fn reset_password(db: &PgPool, token: &str, new: &str) -> Result<()> {
    let invalid = || AppError::invalid("Link inválido, usado ou expirado.");
    let token_hash = sha(token.trim());
    let user: Uuid = sqlx::query_scalar(
        "SELECT user_id FROM password_resets WHERE token_hash=$1 AND used_at IS NULL AND expires_at > now()",
    )
    .bind(&token_hash)
    .fetch_optional(db)
    .await?
    .ok_or_else(invalid)?;
    check_password(new)?;
    let hash = hash_password(new.to_string()).await?;
    let mut tx = db.begin().await?;
    sqlx::query("SELECT 1 FROM users WHERE id=$1 FOR UPDATE")
        .bind(user)
        .execute(&mut *tx)
        .await?;
    let (created_by, household): (Option<Uuid>, Option<Uuid>) = sqlx::query_as(
        "UPDATE password_resets SET used_at=now() WHERE token_hash=$1 AND used_at IS NULL AND expires_at > now() RETURNING created_by, household_id",
    )
    .bind(&token_hash)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(invalid)?;
    if let (Some(admin), Some(household)) = (created_by, household) {
        // A situação pode ter mudado desde a emissão do link.
        let a = Actor {
            household,
            user: admin,
        };
        if !can_reset(&mut tx, a, user).await? {
            return Err(invalid());
        }
        audit(
            &mut tx,
            Actor { household, user },
            "member",
            Some(user),
            "senha redefinida por link",
            serde_json::json!({}),
        )
        .await?;
    }
    replace_password(&mut tx, user, &hash, None).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn create_household(db: &PgPool, user: Uuid, name: &str) -> Result<Uuid> {
    let name = name.trim();
    if name.is_empty() || name.len() > 60 {
        return Err(AppError::invalid("Dê um nome à casa."));
    }
    let hid = Uuid::new_v4();
    let mut tx = db.begin().await?;
    sqlx::query("INSERT INTO households (id,name) VALUES ($1,$2)")
        .bind(hid)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO members (household_id,user_id,role) VALUES ($1,$2,'admin')")
        .bind(hid)
        .bind(user)
        .execute(&mut *tx)
        .await?;
    for (kind, wname) in [
        ("cash", "Conta"),
        ("cash", "Carteira"),
        ("vr", "Vale-refeição (VR)"),
        ("va", "Vale-alimentação (VA)"),
    ] {
        sqlx::query("INSERT INTO wallets (id,household_id,kind,name) VALUES ($1,$2,$3,$4)")
            .bind(Uuid::new_v4())
            .bind(hid)
            .bind(kind)
            .bind(wname)
            .execute(&mut *tx)
            .await?;
    }
    let categories = EXPENSE_CATEGORIES
        .iter()
        .map(|c| ("expense", c))
        .chain(INCOME_CATEGORIES.iter().map(|c| ("income", c)));
    for (kind, cname) in categories {
        sqlx::query("INSERT INTO categories (id,household_id,kind,name) VALUES ($1,$2,$3,$4)")
            .bind(Uuid::new_v4())
            .bind(hid)
            .bind(kind)
            .bind(cname)
            .execute(&mut *tx)
            .await?;
    }
    audit(
        &mut tx,
        Actor {
            household: hid,
            user,
        },
        "household",
        Some(hid),
        "casa criada",
        serde_json::json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(hid)
}

/// Papel do usuário na casa; erro se não for membro ativo.
pub async fn role(conn: &mut PgConnection, hid: Uuid, user: Uuid) -> Result<String> {
    sqlx::query_scalar("SELECT role FROM members WHERE household_id=$1 AND user_id=$2 AND active")
        .bind(hid)
        .bind(user)
        .fetch_optional(conn)
        .await?
        .ok_or(AppError::Forbidden)
}

pub async fn require_admin(conn: &mut PgConnection, a: Actor) -> Result<()> {
    if role(conn, a.household, a.user).await? != "admin" {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// Convite de uso único válido por 48 horas. Retorna o token (só o hash é guardado).
pub async fn create_invite(db: &PgPool, a: Actor, role_name: &str) -> Result<String> {
    if !matches!(role_name, "admin" | "member") {
        return Err(AppError::invalid("Papel inválido."));
    }
    let mut tx = db.begin().await?;
    require_admin(&mut tx, a).await?;
    let token = random_token();
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO invites (id,household_id,token_hash,role,created_by,expires_at) VALUES ($1,$2,$3,$4,$5,now() + interval '48 hours')")
        .bind(id)
        .bind(a.household)
        .bind(sha(&token))
        .bind(role_name)
        .bind(a.user)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        a,
        "invite",
        Some(id),
        "convite criado",
        serde_json::json!({"papel": role_name}),
    )
    .await?;
    tx.commit().await?;
    Ok(token)
}

pub async fn accept_invite(db: &PgPool, user: Uuid, token: &str) -> Result<Uuid> {
    let mut tx = db.begin().await?;
    // Consumo atômico: só uma transação consegue marcar o convite como usado.
    let row: Option<(Uuid, Uuid, String)> = sqlx::query_as(
        "UPDATE invites SET used_at=now(), used_by=$2 WHERE token_hash=$1 AND used_at IS NULL AND revoked_at IS NULL AND expires_at > now()
         RETURNING id, household_id, role",
    )
    .bind(sha(token.trim()))
    .bind(user)
    .fetch_optional(&mut *tx)
    .await?;
    let (id, hid, role_name) =
        row.ok_or_else(|| AppError::invalid("Convite inválido, usado ou expirado."))?;
    sqlx::query(
        "INSERT INTO members (household_id,user_id,role) VALUES ($1,$2,$3)
         ON CONFLICT (household_id,user_id) DO UPDATE SET role = CASE WHEN members.active THEN members.role ELSE EXCLUDED.role END, active=true",
    )
    .bind(hid)
    .bind(user)
    .bind(role_name)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        Actor {
            household: hid,
            user,
        },
        "invite",
        Some(id),
        "convite aceito",
        serde_json::json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(hid)
}

/// Muda papel (`Some`) ou remove (`None`) um membro, sem nunca ficar sem administrador.
pub async fn set_member(db: &PgPool, a: Actor, target: Uuid, new_role: Option<&str>) -> Result<()> {
    let mut tx = db.begin().await?;
    // Trava a casa para serializar mudanças concorrentes de administradores.
    sqlx::query("SELECT 1 FROM households WHERE id=$1 FOR UPDATE")
        .bind(a.household)
        .execute(&mut *tx)
        .await?;
    require_admin(&mut tx, a).await?;
    let current = role(&mut tx, a.household, target)
        .await
        .map_err(|_| AppError::NotFound)?;
    if current == "admin" && new_role != Some("admin") {
        let admins: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM members WHERE household_id=$1 AND role='admin' AND active",
        )
        .bind(a.household)
        .fetch_one(&mut *tx)
        .await?;
        if admins <= 1 {
            return Err(AppError::invalid(
                "A casa precisa de ao menos um administrador.",
            ));
        }
    }
    match new_role {
        Some(r @ ("admin" | "member")) => {
            sqlx::query("UPDATE members SET role=$3 WHERE household_id=$1 AND user_id=$2")
                .bind(a.household)
                .bind(target)
                .bind(r)
                .execute(&mut *tx)
                .await?;
        }
        Some(_) => return Err(AppError::invalid("Papel inválido.")),
        None => {
            sqlx::query("UPDATE members SET active=false WHERE household_id=$1 AND user_id=$2")
                .bind(a.household)
                .bind(target)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE phone_links SET revoked_at=now() WHERE household_id=$1 AND user_id=$2 AND revoked_at IS NULL")
                .bind(a.household)
                .bind(target)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE drafts SET state='cancelled' WHERE household_id=$1 AND user_id=$2 AND state IN ('collecting','awaiting','correcting')")
                .bind(a.household)
                .bind(target)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "UPDATE sessions SET household_id=NULL WHERE household_id=$1 AND user_id=$2",
            )
            .bind(a.household)
            .bind(target)
            .execute(&mut *tx)
            .await?;
        }
    }
    audit(
        &mut tx,
        a,
        "member",
        Some(target),
        if new_role.is_some() {
            "papel alterado"
        } else {
            "membro removido"
        },
        serde_json::json!({"papel": new_role}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Telefone brasileiro normalizado em E.164 sem "+": 55DDDNÚMERO.
pub fn normalize_phone(input: &str) -> Option<String> {
    let plus = input.trim().starts_with('+');
    let mut d: String = input.chars().filter(char::is_ascii_digit).collect();
    if !plus && (d.len() == 10 || d.len() == 11) {
        d = format!("55{d}");
    }
    (12..=15).contains(&d.len()).then_some(d)
}

/// Cria desafio de 6 dígitos (10 minutos, 5 tentativas). Apenas administradores gerenciam números.
pub async fn create_phone_challenge(
    db: &PgPool,
    a: Actor,
    member: Uuid,
    instance: &str,
    phone: &str,
) -> Result<String> {
    let phone = normalize_phone(phone)
        .ok_or_else(|| AppError::invalid("Telefone inválido. Use DDD + número."))?;
    let mut tx = db.begin().await?;
    require_admin(&mut tx, a).await?;
    role(&mut tx, a.household, member)
        .await
        .map_err(|_| AppError::NotFound)?;
    let code = format!("{:06}", OsRng.gen_range(0..1_000_000));
    sqlx::query("UPDATE phone_challenges SET used_at=now() WHERE household_id=$1 AND instance=$2 AND phone=$3 AND used_at IS NULL")
        .bind(a.household)
        .bind(instance)
        .bind(&phone)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO phone_challenges (id,household_id,user_id,instance,phone,code_hash,expires_at) VALUES ($1,$2,$3,$4,$5,$6,now()+interval '10 minutes')")
        .bind(Uuid::new_v4())
        .bind(a.household)
        .bind(member)
        .bind(instance)
        .bind(&phone)
        .bind(sha(&format!("{phone}:{code}")))
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        a,
        "phone",
        Some(member),
        "desafio de vínculo criado",
        serde_json::json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(code)
}

/// Tenta concluir o vínculo a partir de uma mensagem recebida do próprio número.
pub async fn verify_phone(
    conn: &mut PgConnection,
    instance: &str,
    phone: &str,
    code: &str,
) -> Result<bool> {
    let pending: Vec<(Uuid, Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT id,household_id,user_id,code_hash FROM phone_challenges
         WHERE instance=$1 AND phone=$2 AND used_at IS NULL AND expires_at > now() AND attempts < 5 FOR UPDATE",
    )
    .bind(instance)
    .bind(phone)
    .fetch_all(&mut *conn)
    .await?;
    let expected = sha(&format!("{phone}:{code}"));
    let Some(found) = pending.iter().find(|p| p.3 == expected) else {
        sqlx::query("UPDATE phone_challenges SET attempts=attempts+1 WHERE instance=$1 AND phone=$2 AND used_at IS NULL")
            .bind(instance)
            .bind(phone)
            .execute(conn)
            .await?;
        return Ok(false);
    };
    sqlx::query("UPDATE phone_challenges SET used_at=now() WHERE id=$1")
        .bind(found.0)
        .execute(&mut *conn)
        .await?;
    role(&mut *conn, found.1, found.2).await?;
    sqlx::query("UPDATE phone_links SET revoked_at=now() WHERE household_id=$1 AND instance=$2 AND phone=$3 AND revoked_at IS NULL")
        .bind(found.1)
        .bind(instance)
        .bind(phone)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO phone_links (id,household_id,user_id,instance,phone) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(Uuid::new_v4())
    .bind(found.1)
    .bind(found.2)
    .bind(instance)
    .bind(phone)
    .execute(&mut *conn)
    .await?;
    audit(
        conn,
        Actor {
            household: found.1,
            user: found.2,
        },
        "phone",
        Some(found.2),
        "telefone vinculado",
        serde_json::json!({}),
    )
    .await?;
    Ok(true)
}

pub async fn revoke_phone(db: &PgPool, a: Actor, link: Uuid) -> Result<()> {
    let mut tx = db.begin().await?;
    require_admin(&mut tx, a).await?;
    let row: Option<(Uuid, String, String)> = sqlx::query_as(
        "UPDATE phone_links SET revoked_at=now() WHERE id=$1 AND household_id=$2 AND revoked_at IS NULL RETURNING user_id, instance, phone",
    )
    .bind(link)
    .bind(a.household)
    .fetch_optional(&mut *tx)
    .await?;
    let (user, instance, phone) = row.ok_or(AppError::NotFound)?;
    sqlx::query("UPDATE drafts SET state='cancelled' WHERE household_id=$1 AND instance=$2 AND phone=$3 AND state IN ('collecting','awaiting','correcting')")
        .bind(a.household)
        .bind(&instance)
        .bind(&phone)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE outbox SET status='failed', last_error='vínculo revogado' WHERE instance=$1 AND phone=$2 AND status='pending'")
        .bind(&instance)
        .bind(&phone)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        a,
        "phone",
        Some(user),
        "vínculo revogado",
        serde_json::json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}
