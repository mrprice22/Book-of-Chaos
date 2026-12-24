import { graphSource } from './graphSource';

describe('graphSource', () => {
  it('numbers nodes in document order and draws each edge', () => {
    expect(
      graphSource({
        nodes: [
          { id: 'gate', label: 'The gate' },
          { id: 'hall', label: 'Hall' },
        ],
        edges: [{ from: 'gate', to: 'hall', label: 'opens' }],
      }),
    ).toBe(
      ['flowchart TD', '  n0["The gate"]', '  n1["Hall"]', '  n0 -->|"opens"| n1'].join(
        '\n',
      ),
    );
  });

  it('escapes labels, so arbitrary text cannot break the source', () => {
    const source = graphSource({
      nodes: [
        { id: 'a', label: 'say "hi" [now]' },
        { id: 'b', label: 'b' },
      ],
      edges: [{ from: 'a', to: 'b', label: 'x | y' }],
    });
    expect(source).toContain('n0["say #quot;hi#quot; #91;now#93;"]');
    expect(source).toContain('n0 -->|"x #124; y"| n1');
  });

  it('never uses a document id as a Mermaid id', () => {
    const source = graphSource({
      nodes: [{ id: 'click n0 "javascript:x"', label: 'L' }],
      edges: [],
    });
    expect(source).toBe('flowchart TD\n  n0["L"]');
  });

  it('gives the same source for the same graph', () => {
    const graph = {
      nodes: [
        { id: 'a', label: 'a' },
        { id: 'b', label: 'b' },
      ],
      edges: [{ from: 'a', to: 'b' }],
    };
    expect(graphSource(graph)).toBe(graphSource(structuredClone(graph)));
  });
});
