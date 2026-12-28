package main

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"
)

type fakeEntry struct {
	confirm, remove string
	confirmed       bool
}
type fakeStore struct {
	mu       sync.Mutex
	entries  map[string]fakeEntry
	requests chan struct{}
}

func (f *fakeStore) Request(_ context.Context, email string, ch, uh []byte, _ time.Time) (bool, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	defer func() { f.requests <- struct{}{} }()
	if _, ok := f.entries[email]; ok {
		return false, nil
	}
	f.entries[email] = fakeEntry{confirm: string(ch), remove: string(uh)}
	return true, nil
}
func (f *fakeStore) Confirm(_ context.Context, h []byte) (bool, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	for k, e := range f.entries {
		if !e.confirmed && e.confirm == string(h) {
			e.confirmed = true
			f.entries[k] = e
			return true, nil
		}
	}
	return false, nil
}
func (f *fakeStore) Unsubscribe(_ context.Context, h []byte) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	for k, e := range f.entries {
		if e.remove == string(h) {
			delete(f.entries, k)
		}
	}
	return nil
}

type sent struct{ email, confirm, remove string }
type fakeMail chan sent

func (m fakeMail) Send(_ context.Context, e, c, u string) error { m <- sent{e, c, u}; return nil }
func TestConsentLifecycle(t *testing.T) {
	store := &fakeStore{entries: map[string]fakeEntry{}, requests: make(chan struct{}, 2)}
	m := make(fakeMail, 2)
	s := newService(store, m)
	defer close(s.queue)
	h := s.routes()
	post := func(path, body, content string) *httptest.ResponseRecorder {
		r := httptest.NewRequest(http.MethodPost, path, strings.NewReader(body))
		r.Header.Set("Content-Type", content)
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		return w
	}
	if w := post("/subscribe", `{"email":"Alice@example.com","consent":false}`, "application/json"); w.Code != 400 {
		t.Fatal(w.Code)
	}
	first := post("/subscribe", `{"email":"Alice@example.com","consent":true}`, "application/json")
	if first.Code != 202 {
		t.Fatal(first.Code)
	}
	var letter sent
	select {
	case letter = <-m:
	case <-time.After(time.Second):
		t.Fatal("no mail")
	}
	if letter.email != "alice@example.com" {
		t.Fatal("not canonical")
	}
	if strings.Contains(first.Body.String(), letter.confirm) {
		t.Fatal("token leak")
	}
	duplicate := post("/subscribe", `{"email":"alice@example.com","consent":true}`, "application/json")
	select {
	case <-store.requests:
	case <-time.After(time.Second):
		t.Fatal("first request not processed")
	}
	select {
	case <-store.requests:
	case <-time.After(time.Second):
		t.Fatal("duplicate not checked")
	}
	if duplicate.Code != first.Code || duplicate.Body.String() != first.Body.String() {
		t.Fatal("enumeration")
	}
	get := httptest.NewRecorder()
	h.ServeHTTP(get, httptest.NewRequest("GET", "/confirm?token="+letter.confirm, nil))
	if get.Code != 200 || !strings.Contains(get.Body.String(), "<form") {
		t.Fatal("missing confirmation form")
	}
	store.mu.Lock()
	pending := store.entries[letter.email]
	store.mu.Unlock()
	if pending.confirmed {
		t.Fatal("GET mutated state")
	}
	if w := post("/confirm", "token="+letter.confirm, "application/x-www-form-urlencoded"); !strings.Contains(w.Body.String(), "Confirmed.") {
		t.Fatal(w.Body.String())
	}
	if w := post("/confirm", "token="+letter.confirm, "application/x-www-form-urlencoded"); !strings.Contains(w.Body.String(), "already used") {
		t.Fatal(w.Body.String())
	}
	if w := post("/unsubscribe", "token="+letter.remove, "application/x-www-form-urlencoded"); w.Code != 200 {
		t.Fatal(w.Code)
	}
	store.mu.Lock()
	_, exists := store.entries[letter.email]
	store.mu.Unlock()
	if exists {
		t.Fatal("unsubscribe retained email")
	}
}
func TestValidationAndLimiter(t *testing.T) {
	for _, e := range []string{"a", "Name <a@example.com>", "a@example.com\r\nBcc:bad", "a@localhost", "a @example.com", "例@example.com"} {
		if _, ok := validEmail(e); ok {
			t.Fatalf("accepted %q", e)
		}
	}
	now := time.Now()
	l := limiter{entries: map[string]bucket{}, now: func() time.Time { return now }}
	for i := 0; i < 5; i++ {
		if !l.allow("1") {
			t.Fatal(i)
		}
	}
	if l.allow("1") {
		t.Fatal("limit missed")
	}
	now = now.Add(16 * time.Minute)
	if !l.allow("1") {
		t.Fatal("window not reset")
	}
	a, hash, err := token()
	if err != nil {
		t.Fatal(err)
	}
	b, ok := tokenHash(a)
	if !ok || string(b) != string(hash) {
		t.Fatal("hash mismatch")
	}
	if _, ok = tokenHash("invalid"); ok {
		t.Fatal("invalid token accepted")
	}
	var out map[string]string
	w := httptest.NewRecorder()
	respond(w, 202, "ok")
	if json.Unmarshal(w.Body.Bytes(), &out) != nil || out["message"] != "ok" {
		t.Fatal(w.Body.String())
	}
}
