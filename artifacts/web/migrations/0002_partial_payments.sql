-- Baixa parcial: a parte liquidada vira uma linha própria ligada ao compromisso original,
-- que passa a guardar somente o saldo pendente. A soma das linhas continua sendo o total.
ALTER TABLE transactions ADD COLUMN split_of uuid REFERENCES transactions(id);
CREATE INDEX tx_split_idx ON transactions (split_of) WHERE split_of IS NOT NULL;
-- Revisão do rascunho: cresce a cada alteração dos campos antes da confirmação.
ALTER TABLE drafts ADD COLUMN revision int NOT NULL DEFAULT 1;
