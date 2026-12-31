package main

import (
	"bytes"
	"context"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"fmt"
	"google.golang.org/grpc/metadata"
	"google.golang.org/protobuf/proto"
	"io"
	"net/http"
	"net/url"
	"strings"
)

// HTTPS is opt-in. Bind the grant to one TLS origin and never forward redirects.
func hostedClient(cfg pairing) (*http.Client, error) {
	u, err := url.Parse(cfg.Endpoint)
	if err != nil || u.Scheme != "https" || u.Hostname() == "" || u.User != nil || cfg.Endpoint != "https://"+u.Host || len(cfg.TransportToken) < 40 || strings.ContainsAny(cfg.TransportToken, " \t\r\n") {
		return nil, errors.New("invalid hosted pairing")
	}
	t := &tls.Config{MinVersion: tls.VersionTLS12}
	if cfg.Root != "" {
		t.RootCAs = x509.NewCertPool()
		if !t.RootCAs.AppendCertsFromPEM([]byte(cfg.Root)) {
			return nil, errors.New("invalid authority")
		}
	}
	return &http.Client{Transport: &http.Transport{TLSClientConfig: t, ForceAttemptHTTP2: true}, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}, nil
}
func (h *host) remote(ctx context.Context, method string, req, res any) error {
	in, err := proto.Marshal(req.(proto.Message))
	if err != nil {
		return err
	}
	r, err := http.NewRequestWithContext(ctx, "POST", h.cfg.Endpoint+"/host/"+method, bytes.NewReader(in))
	if err != nil {
		return err
	}
	md, _ := metadata.FromOutgoingContext(ctx)
	for _, key := range []string{"authorization", "x-supertag-protocol", "x-supertag-host-generation"} {
		if a := md.Get(key); len(a) == 1 {
			r.Header.Set(key, a[0])
		}
	}
	r.Header.Set("X-Device-Grant", h.cfg.TransportToken)
	r.Header.Set("Content-Type", "application/x-protobuf")
	resp, err := h.http.Do(r)
	if err != nil {
		return fmt.Errorf("%s transport unavailable", method)
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return fmt.Errorf("%s HTTP %d", method, resp.StatusCode)
	}
	b, err := io.ReadAll(io.LimitReader(resp.Body, (1<<20)+1))
	if err != nil || len(b) > 1<<20 {
		return errors.New("invalid host response")
	}
	return proto.Unmarshal(b, res.(proto.Message))
}
func (h *host) disconnect() {
	if h.http != nil {
		h.http.CloseIdleConnections()
	}
	if h.c != nil {
		h.c.Close()
	}
}
