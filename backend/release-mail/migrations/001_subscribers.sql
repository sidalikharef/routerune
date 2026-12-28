-- Apply once in a dedicated database; this service creates no other tables.
CREATE TABLE IF NOT EXISTS release_subscribers (
    email text PRIMARY KEY,
    consent_at timestamptz NOT NULL DEFAULT now(),
    status text NOT NULL CHECK (status IN ('pending','confirmed')),
    confirmation_hash bytea UNIQUE,
    confirmation_expires_at timestamptz,
    unsubscribe_hash bytea NOT NULL UNIQUE,
    confirmed_at timestamptz,
    CHECK (octet_length(unsubscribe_hash)=32),
    CHECK (confirmation_hash IS NULL OR octet_length(confirmation_hash)=32),
    CHECK (
      (status='pending' AND confirmation_hash IS NOT NULL AND confirmation_expires_at IS NOT NULL AND confirmed_at IS NULL)
      OR (status='confirmed' AND confirmation_hash IS NULL AND confirmation_expires_at IS NULL AND confirmed_at IS NOT NULL)
    )
);
