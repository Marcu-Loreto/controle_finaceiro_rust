-- Aparelhos conectados: identificador público (o hash do token nunca vai para a página)
-- e um rótulo curto do aparelho. O User-Agent completo e o IP não são guardados.
ALTER TABLE sessions ADD COLUMN id uuid NOT NULL DEFAULT gen_random_uuid() UNIQUE;
ALTER TABLE sessions ADD COLUMN device text NOT NULL DEFAULT '';
CREATE INDEX sessions_user_idx ON sessions (user_id);
