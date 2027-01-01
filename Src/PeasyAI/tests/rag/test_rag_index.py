import json
from pathlib import Path
import sys

import pytest

PROJECT_ROOT = Path(__file__).parent.parent.parent
SRC_ROOT = PROJECT_ROOT / "src"
sys.path.insert(0, str(SRC_ROOT))

from core.rag import p_corpus
from core.rag.rag_service import RAGService
from core.rag.vector_store import VectorStore, Document, SearchResult
from core.rag.embeddings import EmbeddingProvider, get_embedding_provider
from core.rag.p_corpus import PCorpus, PExample


def test_vector_store_add_and_search(tmp_path):
    store = VectorStore(persist_path=str(tmp_path / "test_vectors.json"))
    provider = get_embedding_provider()

    doc1 = Document(
        id="doc1",
        content="The P programming language is designed for distributed systems.",
        embedding=provider.embed("The P programming language is designed for distributed systems."),
        metadata={"name": "doc1", "category": "documentation"},
    )
    doc2 = Document(
        id="doc2",
        content="Python is a popular programming language.",
        embedding=provider.embed("Python is a popular programming language."),
        metadata={"name": "doc2", "category": "documentation"},
    )
    store.add(doc1)
    store.add(doc2)

    assert store.count() == 2

    query_embedding = provider.embed("What is P programming language?")
    results = store.search(query_embedding, top_k=2)
    assert len(results) == 2
    assert isinstance(results[0], SearchResult)


def test_vector_store_persistence(tmp_path):
    persist_path = str(tmp_path / "persist_test.json")
    provider = get_embedding_provider()

    store1 = VectorStore(persist_path=persist_path)
    store1.add(Document(
        id="persist1",
        content="Test document one.",
        embedding=provider.embed("Test document one."),
        metadata={"name": "persist1"},
    ))
    store1.add(Document(
        id="persist2",
        content="Test document two.",
        embedding=provider.embed("Test document two."),
        metadata={"name": "persist2"},
    ))
    assert store1.count() == 2

    store2 = VectorStore(persist_path=persist_path)
    assert store2.count() == 2

    query_embedding = provider.embed("test document")
    results = store2.search(query_embedding, top_k=1)
    assert len(results) == 1


def test_corpus_index_and_search(tmp_path):
    corpus = PCorpus(store_path=str(tmp_path / "test_corpus"))

    example = PExample(
        id="test_machine_1",
        name="TestMachine",
        description="A simple test machine for distributed locking",
        code='machine TestMachine {\n  start state Init {\n    entry { }\n  }\n}',
        category="machine",
        tags=["test", "distributed-lock"],
        project_name="TestProject",
    )
    corpus.add_example(example)
    assert corpus.count() == 1

    results = corpus.search("distributed lock machine", top_k=1)
    assert len(results) >= 1
    assert results[0].document.metadata["name"] == "TestMachine"


class FakeEmbeddings(EmbeddingProvider):
    """One dimension for each of a few words, which is enough to test the search without a model."""

    WORDS = ["lock", "paxos", "commit", "timer", "invariant", "bank"]
    dimension = len(WORDS)

    def embed(self, text):
        return [float(text.lower().count(w)) + 0.01 for w in self.WORDS]

    def embed_batch(self, texts):
        return [self.embed(t) for t in texts]


@pytest.fixture(scope="module")
def bundled(tmp_path_factory):
    corpus = PCorpus(str(tmp_path_factory.mktemp("bundled")), FakeEmbeddings())
    assert corpus.refresh_bundled() > 0
    return corpus


def _found(corpus, category, project):
    docs = corpus.vector_store.list_all(limit=100_000)
    return {
        d.metadata["name"]
        for d in docs
        if d.metadata["category"] == category and d.metadata["project_name"] == project
    }


def test_every_declaration_of_the_examples_is_found(bundled):
    project = "TwoPhaseCommit"
    assert _found(bundled, "machine", project) == {"Coordinator", "Participant", "Client", "Driver"}
    assert _found(bundled, "spec", project) == {"Progress", "Tests properties"}
    assert _found(bundled, "test", project) == {"tcTwoPhaseCommit", "Tests"}
    assert _found(bundled, "types", project) == {"TwoPhaseCommit types and events"}
    assert _found(bundled, "full_project", project) == {"TwoPhaseCommit"}
    # Each pattern of the reference is an entry of its own.
    assert "Pattern Quorum" in _found(bundled, "documentation", "PeasyAI_Docs")


def test_project_name_comes_from_the_project_file(tmp_path):
    (tmp_path / "new" / "src").mkdir(parents=True)
    (tmp_path / "new" / "p.toml").write_text('# a comment\n[project]\nname = "Bank"\n')
    (tmp_path / "new" / "src" / "A.p").write_text("machine A(size: int) { }")
    (tmp_path / "old").mkdir()
    (tmp_path / "old" / "Lock.pproj").write_text("<Project/>")
    (tmp_path / "old" / "B.p").write_text("machine B { }")
    (tmp_path / "unnamed").mkdir()
    (tmp_path / "unnamed" / "p.toml").write_text("[workspace]\n")
    (tmp_path / "unnamed" / "C.p").write_text("machine C { }")
    corpus = PCorpus(str(tmp_path / "store"), FakeEmbeddings())
    assert corpus.index_directory(str(tmp_path)) == 3
    names = {d.metadata["name"]: d.metadata["project_name"] for d in corpus.vector_store.list_all()}
    assert names == {"A": "Bank", "B": "Lock", "C": "unnamed"}


def test_a_new_version_replaces_the_shipped_examples_only(tmp_path, monkeypatch):
    resources = tmp_path / "resources"
    (resources / "rag_examples" / "Bank" / "src").mkdir(parents=True)
    example = resources / "rag_examples" / "Bank" / "src" / "A.p"
    example.write_text("machine Old { }")
    (resources / "context_files").mkdir()
    monkeypatch.setattr(p_corpus, "RESOURCES_DIR", resources)
    monkeypatch.setattr(p_corpus, "RAG_EXAMPLES_DIR", resources / "rag_examples")
    monkeypatch.setattr(p_corpus, "CONTEXT_FILES_DIR", resources / "context_files")
    mine = tmp_path / "Mine.p"
    mine.write_text("machine Mine { }")

    def corpus():
        return PCorpus(str(tmp_path / "store"), FakeEmbeddings())

    def names(c):
        return {d.metadata["name"] for d in c.vector_store.list_all()}

    # An index of a version that noted nothing about its own files is built again.
    corpus().index_p_file(str(example))
    example.write_text("machine First { }")
    first = corpus()
    assert first.refresh_bundled() == 1
    assert names(first) == {"First"}

    first.index_p_file(str(mine))
    assert corpus().refresh_bundled() == 0, "nothing has changed"

    example.write_text("machine Second { }")
    second = corpus()
    assert second.refresh_bundled() == 1
    assert names(second) == {"Second", "Mine"}
    assert names(corpus()) == {"Second", "Mine"}, "it was written to disk"


def test_context_has_guides_patterns_and_hints(tmp_path, monkeypatch):
    monkeypatch.setattr(p_corpus, "get_embedding_provider", FakeEmbeddings)
    rag = RAGService(corpus_path=str(tmp_path / "store"))
    machine = rag.get_machine_context("a coordinator of a two phase commit with a timeout")
    titles = [doc.splitlines()[0] for doc in machine.documentation]
    assert titles[:2] == ["# P machines", "# P statements"]
    assert any(t.startswith("Two-phase commit.") for t in titles)
    assert any(t.startswith("Timeouts.") for t in titles)
    assert machine.examples and len(machine.syntax_hints) > 10
    assert "`choose(n)` gives 0 to n" in machine.to_prompt_section()

    for context, guides in [
        (rag.get_spec_context("a lock is held by one client"), 1),
        (rag.get_test_context("a lock with two clients"), 2),
        (rag.get_types_context("requests of a bank"), 3),
    ]:
        assert len(context.documentation) >= guides and context.syntax_hints


def test_batch_writes_the_file_once(tmp_path, monkeypatch):
    path = tmp_path / "batch.json"
    store = VectorStore(persist_path=str(path))
    writes = []
    dump = json.dump
    monkeypatch.setattr("core.rag.vector_store.json.dump", lambda *a, **k: (writes.append(1), dump(*a, **k)))
    with store.batch(), store.batch():
        for i in range(3):
            store.add(Document(id=str(i), content="", embedding=[1.0], metadata={}))
        assert not path.exists()
    # The inner batch does not write; the outer one does.
    assert len(writes) == 1
    assert VectorStore(persist_path=str(path)).count() == 3
