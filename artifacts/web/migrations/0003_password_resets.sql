-- Links de redefinição de senha: uso único e curta duração. Só o hash do token é guardado.
-- created_by/household_id nulos indicam link emitido por quem opera o sistema.
CREATE TABLE password_resets (
  token_hash text PRIMARY KEY,
  user_id uuid NOT NULL REFERENCES users(id),
  created_by uuid REFERENCES users(id),
  household_id uuid REFERENCES households(id),
  expires_at timestamptz NOT NULL,
  used_at timestamptz,
  created_at timestamptz NOT NULL DEFAULT now(),
  CHECK ((created_by IS NULL) = (household_id IS NULL))
);
CREATE INDEX password_resets_user_idx ON password_resets (user_id) WHERE used_at IS NULL;
