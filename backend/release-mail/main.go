package main

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"crypto/tls"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"html/template"
	"io"
	"log"
	"net"
	"net/http"
	"net/mail"
	"net/smtp"
	"net/url"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"
)

type Store interface {
	Request(context.Context, string, []byte, []byte, time.Time) (bool, error)
	Confirm(context.Context, []byte) (bool, error)
	Unsubscribe(context.Context, []byte) error
}
type pgStore struct{ pool *pgxpool.Pool }

func (s pgStore) Request(ctx context.Context, email string, confirm, remove []byte, expires time.Time) (bool, error) {
	tag, err := s.pool.Exec(ctx, `INSERT INTO release_subscribers(email,status,confirmation_hash,confirmation_expires_at,unsubscribe_hash)
 VALUES($1,'pending',$2,$3,$4)
 ON CONFLICT(email) DO UPDATE SET consent_at=now(),confirmation_hash=excluded.confirmation_hash,confirmation_expires_at=excluded.confirmation_expires_at,unsubscribe_hash=excluded.unsubscribe_hash
 WHERE release_subscribers.status='pending' AND release_subscribers.consent_at < now()-interval '15 minutes'`, email, confirm, expires, remove)
	return tag.RowsAffected() == 1, err
}
func (s pgStore) Confirm(ctx context.Context, hash []byte) (bool, error) {
	tag, err := s.pool.Exec(ctx, `UPDATE release_subscribers SET status='confirmed',confirmation_hash=NULL,confirmation_expires_at=NULL,confirmed_at=now()
 WHERE status='pending' AND confirmation_hash=$1 AND confirmation_expires_at>now()`, hash)
	return tag.RowsAffected() == 1, err
}
func (s pgStore) Unsubscribe(ctx context.Context, hash []byte) error {
	_, err := s.pool.Exec(ctx, "DELETE FROM release_subscribers WHERE unsubscribe_hash=$1", hash)
	return err
}

type Mailer interface {
	Send(context.Context, string, string, string) error
}
type smtpMailer struct{ host, port, user, password, from, publicURL string }

func (m smtpMailer) Send(ctx context.Context, email, confirm, remove string) error {
	// Force authenticated implicit TLS; no plaintext/opportunistic SMTP.
	dialer := tls.Dialer{NetDialer: &net.Dialer{Timeout: 10 * time.Second}, Config: &tls.Config{ServerName: m.host, MinVersion: tls.VersionTLS12}}
	conn, err := dialer.DialContext(ctx, "tcp", net.JoinHostPort(m.host, m.port))
	if err != nil {
		return err
	}
	defer conn.Close()
	_ = conn.SetDeadline(time.Now().Add(20 * time.Second))
	c, err := smtp.NewClient(conn, m.host)
	if err != nil {
		return err
	}
	defer c.Close()
	if err = c.Auth(smtp.PlainAuth("", m.user, m.password, m.host)); err != nil {
		return err
	}
	if err = c.Mail(m.from); err != nil {
		return err
	}
	if err = c.Rcpt(email); err != nil {
		return err
	}
	w, err := c.Data()
	if err != nil {
		return err
	}
	body := "From: " + m.from + "\r\nTo: " + email + "\r\nSubject: Confirm RouteRune release updates\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\nConfirm your optional release updates subscription:\r\n" + m.publicURL + "/confirm?token=" + url.QueryEscape(confirm) + "\r\n\r\nRemove this request or unsubscribe:\r\n" + m.publicURL + "/unsubscribe?token=" + url.QueryEscape(remove) + "\r\n\r\nIf this was not you, ignore or remove the request.\r\n"
	if _, err = io.WriteString(w, body); err != nil {
		_ = w.Close()
		return err
	}
	if err = w.Close(); err != nil {
		return err
	}
	return c.Quit()
}

type bucket struct {
	start time.Time
	count int
}
type limiter struct {
	mu      sync.Mutex
	entries map[string]bucket
	now     func() time.Time
}

func (l *limiter) allow(key string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := l.now()
	for k, b := range l.entries {
		if now.Sub(b.start) >= 15*time.Minute {
			delete(l.entries, k)
		}
	}
	b, ok := l.entries[key]
	if !ok {
		if len(l.entries) >= 4096 {
			return false
		}
		b = bucket{start: now}
	}
	if b.count >= 5 {
		return false
	}
	b.count++
	l.entries[key] = b
	return true
}
func token() (string, []byte, error) {
	b := make([]byte, 32)
	if _, err := rand.Read(b); err != nil {
		return "", nil, err
	}
	t := base64.RawURLEncoding.EncodeToString(b)
	sum := sha256.Sum256([]byte(t))
	return t, sum[:], nil
}
func tokenHash(t string) ([]byte, bool) {
	b, err := base64.RawURLEncoding.DecodeString(t)
	if err != nil || len(b) != 32 || base64.RawURLEncoding.EncodeToString(b) != t {
		return nil, false
	}
	sum := sha256.Sum256([]byte(t))
	return sum[:], true
}
func validEmail(raw string) (string, bool) {
	raw = strings.ToLower(strings.TrimSpace(raw))
	if len(raw) > 254 || strings.ContainsAny(raw, "\r\n\t ") {
		return "", false
	}
	a, err := mail.ParseAddress(raw)
	if err != nil || a.Address != raw || a.Name != "" || !strings.Contains(raw, "@") {
		return "", false
	}
	for _, r := range raw {
		if r < 33 || r > 126 {
			return "", false
		}
	}
	parts := strings.Split(raw, "@")
	if len(parts) != 2 || len(parts[0]) > 64 || !strings.Contains(parts[1], ".") {
		return "", false
	}
	return raw, true
}

type service struct {
	store  Store
	mailer Mailer
	limit  *limiter
	queue  chan string
}

func newService(store Store, m Mailer) *service {
	s := &service{store: store, mailer: m, limit: &limiter{entries: map[string]bucket{}, now: time.Now}, queue: make(chan string, 64)}
	go s.deliver()
	return s
}
func (s *service) deliver() {
	for email := range s.queue {
		ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
		c, ch, err := token()
		if err != nil {
			cancel()
			continue
		}
		u, uh, err := token()
		if err != nil {
			cancel()
			continue
		}
		requested, err := s.store.Request(ctx, email, ch, uh, time.Now().Add(24*time.Hour))
		if err != nil {
			log.Print("release consent storage failed")
		} else if requested {
			if err = s.mailer.Send(ctx, email, c, u); err != nil {
				log.Print("release confirmation delivery failed")
			}
		}
		cancel()
	}
}
func (s *service) routes() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("POST /subscribe", s.subscribe)
	mux.HandleFunc("GET /confirm", s.form("confirm"))
	mux.HandleFunc("POST /confirm", s.action("confirm"))
	mux.HandleFunc("GET /unsubscribe", s.form("unsubscribe"))
	mux.HandleFunc("POST /unsubscribe", s.action("unsubscribe"))
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Cache-Control", "no-store")
		w.Header().Set("Referrer-Policy", "no-referrer")
		w.Header().Set("X-Content-Type-Options", "nosniff")
		w.Header().Set("Content-Security-Policy", "default-src 'none'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'")
		mux.ServeHTTP(w, r)
	})
}
func respond(w http.ResponseWriter, code int, message string) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	_ = json.NewEncoder(w).Encode(map[string]string{"message": message})
}
func (s *service) subscribe(w http.ResponseWriter, r *http.Request) {
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		host = r.RemoteAddr
	}
	if !s.limit.allow(host) {
		respond(w, 429, "Try again later.")
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, 4096)
	var in struct {
		Email   string `json:"email"`
		Consent bool   `json:"consent"`
	}
	dec := json.NewDecoder(r.Body)
	dec.DisallowUnknownFields()
	if dec.Decode(&in) != nil || dec.Decode(new(any)) != io.EOF || !in.Consent {
		respond(w, 400, "Valid email and explicit consent required.")
		return
	}
	email, ok := validEmail(in.Email)
	if !ok {
		respond(w, 400, "Valid email and explicit consent required.")
		return
	}
	// Process DB lookup and SMTP outside the request to avoid address-dependent timing.
	select {
	case s.queue <- email:
	default:
		respond(w, 503, "Temporarily unavailable.")
		return
	}
	respond(w, 202, "If eligible, a confirmation message will be sent.")
}

var page = template.Must(template.New("consent").Parse(`<!DOCTYPE html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>RouteRune release updates</title><h1>RouteRune release updates</h1><p>{{.Title}}</p><form method="post" action="/{{.Action}}"><input type="hidden" name="token" value="{{.Token}}"><button type="submit">{{.Title}}</button></form></html>`))

func (s *service) form(action string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		t := r.URL.Query().Get("token")
		if _, ok := tokenHash(t); !ok {
			http.Error(w, "Invalid link.", 400)
			return
		}
		title := "Confirm release updates"
		if action == "unsubscribe" {
			title = "Unsubscribe"
		}
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		_ = page.Execute(w, map[string]string{"Title": title, "Action": action, "Token": t})
	}
}
func (s *service) action(action string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		r.Body = http.MaxBytesReader(w, r.Body, 2048)
		if r.ParseForm() != nil {
			http.Error(w, "Invalid link.", 400)
			return
		}
		h, ok := tokenHash(r.PostForm.Get("token"))
		if !ok {
			http.Error(w, "Invalid link.", 400)
			return
		}
		if action == "unsubscribe" {
			if s.store.Unsubscribe(r.Context(), h) != nil {
				http.Error(w, "Temporarily unavailable.", 503)
				return
			}
			w.Write([]byte("Subscription removed, if it existed."))
			return
		}
		confirmed, err := s.store.Confirm(r.Context(), h)
		if err != nil {
			http.Error(w, "Temporarily unavailable.", 503)
			return
		}
		if !confirmed {
			w.Write([]byte("Invalid, expired or already used link."))
			return
		}
		w.Write([]byte("Confirmed. You may unsubscribe using your email link."))
	}
}
func config() (string, smtpMailer, error) {
	dsn := os.Getenv("DATABASE_URL")
	m := smtpMailer{host: os.Getenv("SMTP_HOST"), port: os.Getenv("SMTP_PORT"), user: os.Getenv("SMTP_USER"), password: os.Getenv("SMTP_PASSWORD"), from: os.Getenv("SMTP_FROM"), publicURL: strings.TrimRight(os.Getenv("PUBLIC_URL"), "/")}
	if m.port == "" {
		m.port = "465"
	}
	u, e := url.Parse(m.publicURL)
	normalized, valid := validEmail(m.from)
	m.from = normalized
	if dsn == "" || m.host == "" || m.user == "" || m.password == "" || !valid || e != nil || u.Scheme != "https" || u.Host == "" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.Path != "" {
		return "", m, errors.New("configure database, SMTP implicit TLS credentials and HTTPS PUBLIC_URL")
	}
	return dsn, m, nil
}
func main() {
	dsn, m, err := config()
	if err != nil {
		log.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	pool, err := pgxpool.New(ctx, dsn)
	if err != nil {
		log.Fatal("database initialization failed")
	}
	defer pool.Close()
	if err = pool.Ping(ctx); err != nil {
		log.Fatal("database unavailable")
	}
	addr := os.Getenv("LISTEN_ADDR")
	if addr == "" {
		addr = "127.0.0.1:8090"
	}
	srv := http.Server{Addr: addr, Handler: newService(pgStore{pool}, m).routes(), ReadHeaderTimeout: 5 * time.Second, ReadTimeout: 10 * time.Second, WriteTimeout: 40 * time.Second, IdleTimeout: 30 * time.Second, MaxHeaderBytes: 8192}
	fmt.Println("Optional release mail service listening")
	if err = srv.ListenAndServe(); err != nil && !errors.Is(err, http.ErrServerClosed) {
		log.Fatal("server stopped")
	}
}
