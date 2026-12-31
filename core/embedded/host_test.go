package main

import (
	"os"
	"path/filepath"
	pb "supertag.local/embedded/wire"
	"testing"
)

func TestScope(t *testing.T) {
	h := host{cfg: pairing{Tag: "allowed"}, inputs: []string{"sample"}, outputs: []string{"label"}}
	cases := []struct {
		why string
		run *pb.Run
	}{
		{"foreign tag", &pb.Run{TagId: "foreign", Prompt: "sample"}},
		{"raw input", &pb.Run{TagId: "allowed", Prompt: "private note"}},
		{"tool permission", &pb.Run{TagId: "allowed", Prompt: "sample", AllowedActions: []string{"commands:execute"}}},
		{"workspace", &pb.Run{TagId: "allowed", Prompt: "sample", Workspace: &pb.WorkspaceSpec{}}},
		{"project", &pb.Run{TagId: "allowed", Prompt: "sample", ProjectContext: &pb.ProjectContextGrant{}}},
		{"model mismatch", &pb.Run{TagId: "allowed", Prompt: "sample", HarnessKind: 1}},
	}
	for _, c := range cases {
		if h.accepts(&pb.Assignment{Run: c.run}) {
			t.Error(c.why)
		}
	}
	ok := &pb.Run{TagId: "allowed", Prompt: "sample"}
	if !h.accepts(&pb.Assignment{Run: ok}) {
		t.Error("valid input")
	}
	if h.accepts(&pb.Assignment{Run: ok, NativeMemory: &pb.NativeMemoryGrant{}}) {
		t.Error("memory access")
	}
	if h.accepts(&pb.Assignment{Run: ok, Volume: &pb.AssignedVolume{}}) {
		t.Error("volume access")
	}
	if h.accepts(nil) {
		t.Error("no run")
	}
	h.state.Pending = &pb.InspectAttemptRequest{RunId: "pending"}
	if err := h.finish("private note"); err == nil {
		t.Fatal("allowed arbitrary output")
	}
}

func TestJournal(t *testing.T) {
	h := host{file: filepath.Join(t.TempDir(), "journal")}
	h.state = journal{Credential: "synthetic", Pending: &pb.InspectAttemptRequest{RunId: "pending"}}
	if err := h.save(); err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(h.file)
	if err != nil || info.Mode().Perm() != 0600 {
		t.Fatal("journal not private")
	}
}

func TestDeviceCodes(t *testing.T) {
	if !safeCodes([]string{"defer-1", "local_answer"}) {
		t.Fatal("rejected handles")
	}
	for _, codes := range [][]string{nil, {""}, {"sample", "raw reply"}, {"a\nb"}} {
		if safeCodes(codes) {
			t.Fatal("accepted non-handle")
		}
	}
}
