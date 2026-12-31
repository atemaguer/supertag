package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"
)

// Local configuration is supplied by the app, never by a Run or pairing.
// The operator cannot select a URL or obtain a model credential.
type localModel struct {
	Port      int
	Model     string
	MaxTokens int
}

func (m localModel) valid() bool {
	return m.Port > 0 && m.Port <= 65535 && len(m.Model) <= 128 && strings.TrimSpace(m.Model) != "" &&
		m.MaxTokens > 0 && m.MaxTokens <= 4096
}

func (m localModel) complete(ctx context.Context, prompt string) (string, error) {
	if !m.valid() || strings.TrimSpace(prompt) == "" || len(prompt) > 65536 {
		return "", errors.New("invalid local inference request")
	}
	body, err := json.Marshal(map[string]any{
		"model": m.Model, "max_tokens": m.MaxTokens, "stream": false, "store": false,
		"messages": []map[string]string{{"role": "user", "content": prompt}},
	})
	if err != nil {
		return "", errors.New("invalid local inference request")
	}
	req, err := http.NewRequestWithContext(ctx, "POST", fmt.Sprintf("http://127.0.0.1:%d/v1/chat/completions", m.Port), bytes.NewReader(body))
	if err != nil {
		return "", errors.New("invalid model address")
	}
	req.Header.Set("Content-Type", "application/json")
	// A dedicated transport avoids environment proxies, ambient cookies,
	// redirects and inherited HTTP clients with request logging.
	client := http.Client{Transport: &http.Transport{DisableKeepAlives: true}, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	res, err := client.Do(req)
	if err != nil {
		return "", errors.New("local model unavailable")
	}
	defer res.Body.Close()
	if res.StatusCode != http.StatusOK {
		return "", errors.New("local model refused request")
	}
	var reply struct {
		Choices []struct {
			Finish  string `json:"finish_reason"`
			Message struct {
				Role, Content string
				Tools         []json.RawMessage `json:"tool_calls"`
				Function      *json.RawMessage  `json:"function_call"`
			} `json:"message"`
		} `json:"choices"`
	}
	data, err := io.ReadAll(io.LimitReader(res.Body, 1<<20+1))
	if err != nil || len(data) > 1<<20 || json.Unmarshal(data, &reply) != nil || len(reply.Choices) != 1 {
		return "", errors.New("invalid model response")
	}
	c := reply.Choices[0]
	if c.Finish != "stop" || c.Message.Role != "assistant" || len(c.Message.Tools) != 0 || c.Message.Function != nil || strings.TrimSpace(c.Message.Content) == "" {
		return "", errors.New("incomplete or unsupported model response")
	}
	return c.Message.Content, nil
}

// The text stays inside the application. A separate finish operation emits
// only a predeclared result. There is no inference retry or remote fallback.
func (h *host) infer(prompt string) (string, error) {
	if h.paused || h.local == nil || h.state.Pending == nil {
		return "", errors.New("no active local inference")
	}
	if err := h.renew(); err != nil {
		return "", err
	}
	deadline := time.Now().Add(90 * time.Second)
	if !h.persistent() && h.cfg.Expires < deadline.Unix() {
		deadline = time.Unix(h.cfg.Expires, 0)
	}
	ctx, cancel := context.WithDeadline(context.Background(), deadline)
	defer cancel()

	type outcome struct {
		text string
		err  error
	}
	result := make(chan outcome, 1)
	go func() { v, e := h.local.complete(ctx, prompt); result <- outcome{v, e} }()
	ticker := time.NewTicker(3 * time.Second)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return "", errors.New("inference expired")
		case <-ticker.C:
			if err := h.renew(); err != nil {
				return "", err
			}
		case r := <-result:
			if r.err != nil {
				return "", r.err
			}
			if err := h.renew(); err != nil {
				return "", err
			}
			return r.text, nil
		}
	}
}
