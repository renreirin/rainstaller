package steam

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"strings"
)

// Node represents a node in a Valve KeyValues (VDF/ACF) tree.
// Leaf nodes store a string Value; block nodes store keyed Children.
type Node struct {
	Value    string
	Children map[string]*Node
}

// Get traverses nested Children case-insensitively along keys.
func (n *Node) Get(keys ...string) (*Node, bool) {
	cur := n
	for _, k := range keys {
		if cur == nil || cur.Children == nil {
			return nil, false
		}
		if exact, ok := cur.Children[k]; ok {
			cur = exact
			continue
		}
		var matched *Node
		for name, child := range cur.Children {
			if strings.EqualFold(name, k) {
				matched = child
				break
			}
		}
		if matched == nil {
			return nil, false
		}
		cur = matched
	}
	if cur == nil {
		return nil, false
	}
	return cur, true
}

type tokenKind int

const (
	tokString tokenKind = iota
	tokLBrace
	tokRBrace
)

type token struct {
	kind tokenKind
	val  string
}

// ParseVDF parses a Valve KeyValues (VDF/ACF) stream into a root Node.
func ParseVDF(r io.Reader) (*Node, error) {
	if r == nil {
		return nil, errors.New("steam: nil VDF reader")
	}
	data, err := io.ReadAll(r)
	if err != nil {
		return nil, fmt.Errorf("steam: read VDF: %w", err)
	}
	// Strip optional UTF-8 BOM.
	data = bytes.TrimPrefix(data, []byte{0xEF, 0xBB, 0xBF})

	tokens, err := tokenizeVDF(data)
	if err != nil {
		return nil, err
	}
	root, _, err := parseVDFBlock(tokens, 0, false)
	if err != nil {
		return nil, err
	}
	return root, nil
}

func tokenizeVDF(data []byte) ([]token, error) {
	var tokens []token
	i := 0
	n := len(data)

	for i < n {
		c := data[i]
		if c == ' ' || c == '\t' || c == '\r' || c == '\n' {
			i++
			continue
		}
		if c == '/' && i+1 < n && data[i+1] == '/' {
			i += 2
			for i < n && data[i] != '\n' {
				i++
			}
			continue
		}
		if c == '{' {
			tokens = append(tokens, token{kind: tokLBrace})
			i++
			continue
		}
		if c == '}' {
			tokens = append(tokens, token{kind: tokRBrace})
			i++
			continue
		}
		if c == '"' {
			i++
			var buf strings.Builder
			closed := false
			for i < n {
				ch := data[i]
				if ch == '"' {
					i++
					closed = true
					break
				}
				if ch == '\\' {
					i++
					if i >= n {
						return nil, errors.New("steam: unterminated escape in VDF string")
					}
					switch data[i] {
					case '\\', '"':
						buf.WriteByte(data[i])
					case 'n':
						buf.WriteByte('\n')
					case 't':
						buf.WriteByte('\t')
					case 'r':
						buf.WriteByte('\r')
					default:
						buf.WriteByte(data[i])
					}
					i++
					continue
				}
				buf.WriteByte(ch)
				i++
			}
			if !closed {
				return nil, errors.New("steam: unterminated quoted string in VDF")
			}
			tokens = append(tokens, token{kind: tokString, val: buf.String()})
			continue
		}

		// Unquoted token.
		start := i
		for i < n {
			ch := data[i]
			if ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' || ch == '{' || ch == '}' || ch == '"' {
				break
			}
			if ch == '/' && i+1 < n && data[i+1] == '/' {
				break
			}
			i++
		}
		tokens = append(tokens, token{kind: tokString, val: string(data[start:i])})
	}

	return tokens, nil
}

func parseVDFBlock(tokens []token, pos int, stopOnRBrace bool) (*Node, int, error) {
	node := &Node{Children: make(map[string]*Node)}
	for pos < len(tokens) {
		tok := tokens[pos]
		if tok.kind == tokRBrace {
			if !stopOnRBrace {
				return nil, pos, errors.New("steam: unexpected '}' in VDF")
			}
			return node, pos + 1, nil
		}
		if tok.kind != tokString {
			return nil, pos, errors.New("steam: unexpected '{' in VDF, expected key")
		}
		key := tok.val
		pos++
		if pos >= len(tokens) {
			return nil, pos, fmt.Errorf("steam: unexpected EOF after key %q", key)
		}

		valTok := tokens[pos]
		switch valTok.kind {
		case tokString:
			node.Children[key] = &Node{Value: valTok.val}
			pos++
		case tokLBrace:
			child, nextPos, err := parseVDFBlock(tokens, pos+1, true)
			if err != nil {
				return nil, pos, err
			}
			node.Children[key] = child
			pos = nextPos
		case tokRBrace:
			return nil, pos, fmt.Errorf("steam: unexpected '}' after key %q", key)
		}
	}

	if stopOnRBrace {
		return nil, pos, errors.New("steam: unexpected EOF in VDF, missing '}'")
	}
	return node, pos, nil
}
