-- +goose Up
-- 长期自用的批次和卡密不设置清退或兑换截止时间。
ALTER TABLE tsw_batches ALTER COLUMN planned_at DROP NOT NULL;
ALTER TABLE tsw_cards ALTER COLUMN redemption_deadline DROP NOT NULL;
ALTER TABLE tsw_batches ADD COLUMN invitation_seat_type text NOT NULL DEFAULT 'default'
    CHECK (invitation_seat_type IN ('default', 'prolite'));
-- 已执行的邀请继续使用其冻结的席位类型，新批次默认普通席位。
UPDATE tsw_batches batch SET invitation_seat_type=operation.seat_type
FROM (SELECT DISTINCT ON (batch_id) batch_id,input_snapshot->>'seat_type' AS seat_type
      FROM tsw_operations WHERE operation_type='join' AND input_snapshot->>'seat_type' IN ('default','prolite')
      ORDER BY batch_id,created_at DESC,id DESC) operation
WHERE operation.batch_id=batch.id;

-- +goose Down
-- +goose StatementBegin
DO $$ BEGIN
    IF EXISTS (SELECT 1 FROM tsw_batches WHERE planned_at IS NULL)
       OR EXISTS (SELECT 1 FROM tsw_cards WHERE redemption_deadline IS NULL) THEN
        RAISE EXCEPTION 'Unscheduled batches and cards must be resolved before rollback';
    END IF;
END $$;
-- +goose StatementEnd
ALTER TABLE tsw_cards ALTER COLUMN redemption_deadline SET NOT NULL;
ALTER TABLE tsw_batches ALTER COLUMN planned_at SET NOT NULL;
ALTER TABLE tsw_batches DROP COLUMN invitation_seat_type;
