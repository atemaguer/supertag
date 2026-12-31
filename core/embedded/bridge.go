package main

/*
#include <stdlib.h>
*/
import "C"
import (
	"encoding/json"
	"errors"
	"sync"
	"unsafe"
)

var slot struct {
	sync.Mutex
	current *host
}

// Availability is sampled by the embedding application. Only aggregate
// capacity is reported to the control plane, never battery or thermal data.
type availability struct {
	Active, PowerOK, ThermalOK, ModelReady bool
}

func (a *availability) ready() bool {
	return a != nil && a.Active && a.PowerOK && a.ThermalOK && a.ModelReady
}

type operation struct {
	Availability     *availability
	LocalModel       *localModel
	Prompt           string
	Cmd, Path, Value string
	Inputs, Outputs  []string
}

func apply(op operation) (string, error) {
	slot.Lock()
	defer slot.Unlock()
	h := slot.current
	if op.Cmd == "open" {
		if h != nil || len(op.Inputs) == 0 || len(op.Outputs) == 0 {
			return "", errors.New("invalid adapter or active host")
		}
		if op.LocalModel != nil && !op.LocalModel.valid() {
			return "", errors.New("invalid local model")
		}
		h = &host{inputs: op.Inputs, outputs: op.Outputs, local: op.LocalModel, initial: op.Availability}
		if op.Availability != nil {
			h.paused = !op.Availability.ready()
		}
		if err := h.connect(op.Path); err != nil {
			h.disconnect()
			return "", err
		}
		slot.current = h
		return "ready", nil
	}
	if h == nil {
		return "", errors.New("no active host")
	}
	switch op.Cmd {
	case "availability":
		h.paused = !op.Availability.ready()
		_, err := h.report(!h.paused && h.state.Pending == nil)
		return "", err
	case "next":
		if h.cfg.Kind != "" || op.Availability != nil {
			h.paused = !op.Availability.ready()
			if h.paused {
				_, err := h.report(false)
				return "", err
			}
		}
		return h.next()
	case "renew":
		return "", h.renew()
	case "infer":
		return h.infer(op.Prompt)
	case "finish":
		return "", h.finish(op.Value)
	case "close":
		slot.current = nil
		defer h.disconnect()
		_, err := h.report(false)
		return "", err
	}
	return "", errors.New("unknown operation")
}

//export STEmbeddedStep
func STEmbeddedStep(input *C.char) *C.char {
	var op operation
	err := json.Unmarshal([]byte(C.GoString(input)), &op)
	if err != nil {
		err = errors.New("invalid command encoding")
	}
	var value string
	if err == nil {
		value, err = apply(op)
	}
	result := map[string]string{"value": value}
	if err != nil {
		result = map[string]string{"error": err.Error()}
	}
	b, _ := json.Marshal(result)
	return C.CString(string(b))
}

//export STEmbeddedFree
func STEmbeddedFree(output *C.char) { C.free(unsafe.Pointer(output)) }
