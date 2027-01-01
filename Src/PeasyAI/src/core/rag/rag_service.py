"""
RAG Service for P Code Generation.

Provides context-enriched prompts using similar examples
from the P program corpus.
"""

import os
import re
import logging
from dataclasses import dataclass, field
from pathlib import Path
from typing import List, Dict, Any, Optional

from .p_corpus import CONTEXT_FILES_DIR, PCorpus, PExample
from .vector_store import SearchResult

logger = logging.getLogger(__name__)


# The guides that help with one kind of declaration.
GUIDES = {
    "machine": ["p_machines_guide", "p_statements_guide"],
    "spec": ["p_spec_monitors_guide"],
    "test": ["p_test_cases_guide", "p_module_system_guide"],
    "types": ["p_types_guide", "p_events_guide", "p_enums_guide"],
}

# protocol or pattern in a description -> section of p_documentation_reference.txt
PATTERN_SECTIONS = {
    "client-server": "pattern_client_server",
    "request-response": "pattern_client_server",
    "paxos": "pattern_quorum",
    "quorum": "pattern_quorum",
    "raft": "pattern_leader_election",
    "leader-election": "pattern_leader_election",
    "timer-timeout": "pattern_timeout_and_retry",
    "failure-detector": "pattern_crash_and_restart",
    "two-phase-commit": "pattern_two_phase_commit",
    "test-driver": "pattern_random_setup",
}


@dataclass
class RAGContext:
    """Context retrieved from the corpus."""
    examples: List[Dict[str, Any]] = field(default_factory=list)
    documentation: List[str] = field(default_factory=list)
    syntax_hints: List[str] = field(default_factory=list)
    
    def to_prompt_section(self) -> str:
        """Convert to a prompt section."""
        sections = []
        
        if self.examples:
            sections.append("## Relevant P Code Examples")
            for i, ex in enumerate(self.examples, 1):
                sections.append(f"\n### Example {i}: {ex.get('name', 'Unknown')}")
                if ex.get('description'):
                    sections.append(f"Description: {ex['description']}")
                code = ex.get('code', '')
                if code:
                    sections.append(f"```p\n{code}\n```")
        
        if self.documentation:
            sections.append("\n## P Language Documentation")
            for doc in self.documentation:
                sections.append(doc)
        
        if self.syntax_hints:
            sections.append("\n## Syntax Hints")
            for hint in self.syntax_hints:
                sections.append(f"- {hint}")
        
        return "\n".join(sections)


class RAGService:
    """
    RAG Service for enriching prompts with P examples.
    
    Usage:
        rag = RAGService()
        # Get context for machine generation
        context = rag.get_machine_context("distributed lock manager")
        prompt = f"{context.to_prompt_section()}\n\nGenerate machine: {description}"
    """
    
    def __init__(
        self, 
        corpus_path: Optional[str] = None,
        auto_index: bool = True
    ):
        # Default corpus path
        if corpus_path is None:
            corpus_path = os.environ.get(
                "P_CORPUS_PATH",
                str(Path(__file__).parent.parent.parent.parent / ".p_corpus")
            )
        
        self.corpus = PCorpus(store_path=corpus_path)
        self._indexed = False
        
        # Cache for documentation loaded from modular guide files
        self._doc_cache: Dict[str, str] = {}
        
        if auto_index:
            self._auto_index()

    def _auto_index(self) -> None:
        """
        Index the examples and guides of this package, unless the index has them already.

        If ``P_REPO_PATH`` is set, the models of that repository are added.
        """
        if self.corpus.refresh_bundled() > 0:
            logger.info("Indexed the examples and guides of this package")
        self._indexed = True

        # Optionally index extra files from the full P repo if available
        p_repo = os.environ.get("P_REPO_PATH")
        if p_repo and Path(p_repo).exists():
            logger.info(f"Also indexing extra examples from P repo: {p_repo}")
            extra_dirs = [
                Path(p_repo) / "Tutorial",
                Path(p_repo) / "Tst" / "PortfolioTests",
            ]
            for d in extra_dirs:
                if d.exists():
                    self.corpus.index_directory(str(d))
    
    def _load_guide(self, guide_name: str) -> str:
        """
        Load a modular guide file from the resources/context_files directory.
        Returns the content or empty string if not found.
        """
        if guide_name in self._doc_cache:
            return self._doc_cache[guide_name]
        
        # Try to locate the resources directory
        resources_dir = CONTEXT_FILES_DIR
        guide_path = resources_dir / guide_name
        
        if guide_path.exists():
            try:
                content = guide_path.read_text()
                self._doc_cache[guide_name] = content
                return content
            except Exception as e:
                logger.debug(f"Failed to load guide {guide_name}: {e}")
        
        return ""
    
    def index_directory(self, dir_path: str) -> int:
        """Index P files in a directory."""
        return self.corpus.index_directory(dir_path)
    
    def index_file(self, file_path: str) -> int:
        """Index a single P file."""
        return self.corpus.index_p_file(file_path)
    
    def add_example(self, example: PExample) -> None:
        """Add a custom example."""
        self.corpus.add_example(example)

    def _context_categories(self, context_type: str) -> List[str]:
        if context_type == "machine":
            return ["machine", "full_project", "test"]
        if context_type == "spec":
            return ["spec", "documentation", "full_project"]
        if context_type == "test":
            return ["test", "machine", "full_project", "documentation"]
        if context_type == "types":
            return ["types", "machine", "documentation"]
        return ["machine", "spec", "test", "types", "full_project", "documentation"]

    def _derive_facets(
        self,
        text: str,
        context_type: str,
        context_files: Optional[Dict[str, str]] = None,
    ) -> Dict[str, List[str]]:
        """
        Infer retrieval facets from user description/design text and
        optionally from already-generated context files (types, machines).

        Facets drive multi-lane retrieval beyond protocol names:
        protocol + language construct + pattern.
        """
        # Combine description text with event/type names from context files
        # so facets reflect the actual generated code, not just the prose.
        extra = ""
        if context_files:
            for content in context_files.values():
                extra += " " + content
        lower = ((text or "") + " " + extra).lower()
        protocols: List[str] = []
        constructs: List[str] = []
        patterns: List[str] = []

        # Protocol facets
        if any(k in lower for k in ["paxos", "proposer", "acceptor", "learner"]):
            protocols.append("paxos")
        if any(k in lower for k in ["raft", "leader election", "appendentries", "follower", "candidate", "leader heartbeat"]):
            protocols.append("raft")
        if any(k in lower for k in ["two phase", "2pc", "coordinator", "participant", "atomic commit"]):
            protocols.append("two-phase-commit")
        if any(k in lower for k in ["distributed lock", "mutex", "acquire lock", "release lock"]):
            protocols.append("distributed-lock")
        if any(k in lower for k in ["failure detector", "suspect", "heartbeat timeout", "crash detector",
                                      "heartbeat", "liveness check", "node crash", "node failure"]):
            protocols.append("failure-detector")
        if any(k in lower for k in ["ring", "token ring", "chang-roberts", "ring election"]):
            protocols.append("ring-election")
        if any(k in lower for k in ["client server", "client-server", "request response", "rpc"]):
            protocols.append("client-server")

        # Construct facets
        construct_hints = {
            "send": ["send", "message"],
            "receive": ["receive", "request-response", "blocking"],
            "goto": ["goto", "transition", "state"],
            "defer": ["defer"],
            "ignore": ["ignore"],
            "announce": ["announce", "monitor init"],
            "new-machine": ["new machine", "spawn", "create machine"],
            "hot-state": ["hot state", "eventually", "liveness"],
            "cold-state": ["cold state"],
            "spec-machine": ["spec", "monitor", "safety"],
            "module-system": ["module", "compose", "union"],
            "test-case": ["test", "checker", "schedule"],
            "events": ["event", "payload"],
            "types": ["type", "tuple"],
            "enums": ["enum"],
            "nondeterminism": ["choose(", "nondeterministic", "random"],
            "assertions": ["assert"],
            "invariants": ["invariant", "always", "never"],
            "actions": ["action", "spontaneous", "timeout", "crash"],
            "options": ["option", "optional", "may be missing"],
            "for-loop": ["for each", "iterate", "all of"],
            "while-loop": ["while"],
        }
        for facet, kws in construct_hints.items():
            if any(kw in lower for kw in kws):
                constructs.append(facet)

        # Pattern facets
        if any(k in lower for k in ["broadcast", "fan-out", "multicast"]):
            patterns.append("broadcast")
        if any(k in lower for k in ["quorum", "majority"]):
            patterns.append("quorum")
        if any(k in lower for k in ["timeout", "timer", "heartbeat", "periodic",
                                      "etimeout", "estarttimer", "ecanceltimer"]):
            patterns.append("timer-timeout")
        if any(k in lower for k in ["setup", "initialize", "bootstrap", "wiring"]):
            patterns.append("setup-event")
            patterns.append("machine-wiring")
        if any(k in lower for k in ["test driver", "scenario"]):
            patterns.append("test-driver")
        if any(k in lower for k in ["request response", "request-response", "rpc", "blocking receive"]):
            patterns.append("request-response")
        if any(k in lower for k in ["coffee", "espresso", "vending", "appliance", "dispenser",
                                      "grinding", "brewing", "idle"]):
            patterns.append("sequential-states")
        if any(k in lower for k in ["election", "leader", "vote", "ballot", "term"]):
            patterns.append("leader-election")

        # Cross-derive: protocols that inherently use certain patterns
        if "failure-detector" in protocols and "timer-timeout" not in patterns:
            patterns.append("timer-timeout")
        if "raft" in protocols:
            if "timer-timeout" not in patterns:
                patterns.append("timer-timeout")
            if "leader-election" not in patterns:
                patterns.append("leader-election")
            if "broadcast" not in patterns:
                patterns.append("broadcast")

        # Context-sensitive defaults
        if context_type == "spec":
            constructs.extend(["spec-machine", "assertions"])
        elif context_type == "test":
            constructs.extend(["test-case", "module-system", "invariants"])
            patterns.append("test-driver")
        elif context_type == "types":
            constructs.extend(["types", "events", "enums"])
        elif context_type == "machine":
            constructs.extend(["send", "goto"])

        def _unique(items: List[str]) -> List[str]:
            seen = set()
            out = []
            for item in items:
                if item not in seen:
                    seen.add(item)
                    out.append(item)
            return out

        return {
            "protocols": _unique(protocols),
            "constructs": _unique(constructs),
            "patterns": _unique(patterns),
        }

    def _build_faceted_query(
        self,
        description: str,
        design_doc: Optional[str],
        context_type: str,
        facets: Dict[str, List[str]],
    ) -> str:
        parts = [context_type, "P language", description]
        if design_doc:
            parts.append(self._extract_keywords(design_doc))
        parts.extend(facets.get("protocols", []))
        parts.extend(facets.get("constructs", []))
        parts.extend(facets.get("patterns", []))
        return " ".join([p for p in parts if p]).strip()

    def _examples_from_results(
        self,
        results: List[SearchResult],
        min_score: float = 0.28,
        limit: int = 3,
    ) -> List[Dict[str, Any]]:
        examples: List[Dict[str, Any]] = []
        for result in results:
            if result.score < min_score:
                continue
            meta = result.document.metadata
            examples.append(
                {
                    "name": meta.get("name"),
                    "description": meta.get("description"),
                    "code": meta.get("code"),
                    "project": meta.get("project_name"),
                    "category": meta.get("category"),
                    "score": result.score,
                }
            )
            if len(examples) >= limit:
                break
        return examples
    
    def _add_guides(
        self, context: RAGContext, context_type: str, facets: Dict[str, List[str]]
    ) -> None:
        """Add the guides for one kind of declaration, and the patterns that the facets ask for."""
        names = [f"modular/{name}.txt" for name in GUIDES[context_type]]
        context.documentation.extend(filter(None, map(self._load_guide, names)))

        reference = self._load_guide("p_documentation_reference.txt")
        wanted = [PATTERN_SECTIONS.get(f) for f in facets["protocols"] + facets["patterns"]]
        for section in dict.fromkeys(filter(None, wanted)):
            match = re.search(rf"<{section}>(.*?)</{section}>", reference, re.S)
            if match:
                context.documentation.append(match[1].strip())

        hints = self._load_guide("p_nuances.txt")
        context.syntax_hints = re.findall(r"^\d+\. (.*)", hints, re.M)

    def get_machine_context(
        self, 
        description: str,
        design_doc: Optional[str] = None,
        num_examples: int = 3,
        context_files: Optional[Dict[str, str]] = None,
    ) -> RAGContext:
        """
        Get context for generating a machine.
        
        Args:
            description: Machine description or name
            design_doc: Optional design document for more context
            num_examples: Number of examples to retrieve
            context_files: Already-generated P files (e.g. types/events)
                           used to enrich facet derivation
            
        Returns:
            RAGContext with relevant examples, documentation, and syntax hints
        """
        context = RAGContext()
        
        facets = self._derive_facets(
            f"{description} {design_doc or ''}",
            context_type="machine",
            context_files=context_files,
        )
        query = self._build_faceted_query(description, design_doc, "machine", facets)

        results = self.corpus.search_faceted(
            query=query,
            top_k=max(4, num_examples + 1),
            categories=self._context_categories("machine"),
            protocols=facets["protocols"],
            constructs=facets["constructs"],
            patterns=facets["patterns"],
        )
        context.examples.extend(
            self._examples_from_results(results, min_score=0.28, limit=max(3, num_examples))
        )
        
        self._add_guides(context, "machine", facets)
        return context
    
    def get_spec_context(
        self, 
        description: str,
        machines: Optional[List[str]] = None,
        num_examples: int = 3
    ) -> RAGContext:
        """Get context for generating a specification."""
        context = RAGContext()
        
        full_desc = description
        if machines:
            full_desc += " " + " ".join(machines)
        facets = self._derive_facets(full_desc, context_type="spec")
        query = self._build_faceted_query(full_desc, None, "specification monitor safety", facets)

        results = self.corpus.search_faceted(
            query=query,
            top_k=max(4, num_examples + 1),
            categories=self._context_categories("spec"),
            protocols=facets["protocols"],
            constructs=facets["constructs"],
            patterns=facets["patterns"],
        )
        context.examples.extend(
            self._examples_from_results(results, min_score=0.26, limit=max(3, num_examples))
        )
        
        self._add_guides(context, "spec", facets)
        return context
    
    def get_test_context(
        self, 
        description: str,
        machines: Optional[List[str]] = None,
        num_examples: int = 3
    ) -> RAGContext:
        """Get context for generating a test."""
        context = RAGContext()
        
        full_desc = description
        if machines:
            full_desc += " " + " ".join(machines)
        facets = self._derive_facets(full_desc, context_type="test")
        query = self._build_faceted_query(full_desc, None, "test driver scenario", facets)

        results = self.corpus.search_faceted(
            query=query,
            top_k=max(4, num_examples + 1),
            categories=self._context_categories("test"),
            protocols=facets["protocols"],
            constructs=facets["constructs"],
            patterns=facets["patterns"],
        )
        context.examples.extend(
            self._examples_from_results(results, min_score=0.26, limit=max(3, num_examples))
        )
        
        self._add_guides(context, "test", facets)
        return context
    
    def get_types_context(
        self, 
        description: str,
        num_examples: int = 3
    ) -> RAGContext:
        """Get context for generating types and events."""
        context = RAGContext()
        
        facets = self._derive_facets(description, context_type="types")
        query = self._build_faceted_query(description, None, "type event enum definition", facets)
        results = self.corpus.search_faceted(
            query=query,
            top_k=max(4, num_examples + 1),
            categories=self._context_categories("types"),
            protocols=facets["protocols"],
            constructs=facets["constructs"],
            patterns=facets["patterns"],
        )
        context.examples.extend(
            self._examples_from_results(results, min_score=0.26, limit=max(3, num_examples))
        )
        
        self._add_guides(context, "types", facets)
        return context
    
    def get_protocol_examples(self, protocol_name: str, top_k: int = 5) -> RAGContext:
        """
        Get examples for a specific protocol type.

        Retrieval is intentionally code-first:
        - Prioritize categories with executable code (machine/spec/test/full_project/types)
        - Penalize pure documentation hits
        - Boost results with matching protocol tags/keywords in code, description, and project name
        """
        context = RAGContext()
        normalized = protocol_name.strip().lower()

        protocol_queries = {
            "paxos": [
                "paxos proposer acceptor learner ballot quorum consensus",
                "single decree paxos prepare accept phase1 phase2",
            ],
            "two-phase commit": [
                "two phase commit coordinator participant prepare commit abort atomicity",
                "2pc transaction commit protocol",
            ],
            "2pc": [
                "two phase commit coordinator participant prepare commit abort atomicity",
                "2pc transaction commit protocol",
            ],
            "raft": [
                "raft leader follower candidate election append entries log replication term",
                "raft consensus leader election heartbeat commit index",
            ],
            "failure detector": [
                "failure detector heartbeat timeout suspect crash monitor",
                "distributed failure detection ping timeout",
            ],
            "distributed lock": [
                "distributed lock acquire release lock server mutual exclusion",
                "lock manager token lock grant revoke",
            ],
        }

        protocol_keywords = {
            "paxos": ["paxos", "proposer", "acceptor", "learner", "ballot", "quorum"],
            "two-phase commit": ["2pc", "two phase", "coordinator", "participant", "prepare", "commit", "abort"],
            "2pc": ["2pc", "two phase", "coordinator", "participant", "prepare", "commit", "abort"],
            "raft": ["raft", "leader", "follower", "candidate", "term", "appendentries", "heartbeat"],
            "failure detector": ["failure", "detector", "timeout", "heartbeat", "suspect", "crash"],
            "distributed lock": ["lock", "acquire", "release", "mutex", "critical section"],
        }
        strict_protocol_tokens = {
            "paxos": ["paxos"],
            "two-phase commit": ["two phase", "2pc"],
            "2pc": ["two phase", "2pc"],
            "raft": ["raft"],
            "failure detector": ["failure detector", "failure-detect", "detector"],
            "distributed lock": ["distributed lock", "lock server", "lock"],
        }

        queries = protocol_queries.get(
            normalized,
            [f"protocol {normalized} distributed system P language"],
        )
        keywords = protocol_keywords.get(normalized, [normalized])

        protocol_facet_map = {
            "paxos": ["paxos"],
            "two-phase commit": ["two-phase-commit"],
            "2pc": ["two-phase-commit"],
            "raft": ["raft"],
            "failure detector": ["failure-detector"],
            "distributed lock": ["distributed-lock"],
        }
        pattern_facet_map = {
            "paxos": ["quorum"],
            "two-phase commit": ["request-response"],
            "2pc": ["request-response"],
            "raft": ["quorum", "timer-timeout"],
            "failure detector": ["timer-timeout"],
            "distributed lock": ["request-response"],
        }
        construct_facet_map = {
            "paxos": ["send", "receive", "goto", "events"],
            "two-phase commit": ["send", "receive", "events"],
            "2pc": ["send", "receive", "events"],
            "raft": ["send", "goto", "events", "types"],
            "failure detector": ["send", "events", "nondeterminism"],
            "distributed lock": ["send", "receive", "events"],
        }

        # Category priority order: code-first
        priority_categories = ["machine", "spec", "test", "full_project", "types"]
        candidate_results: List[SearchResult] = []
        per_bucket_k = max(6, top_k * 3)
        protocol_facets = protocol_facet_map.get(normalized, [normalized])
        pattern_facets = pattern_facet_map.get(normalized, [])
        construct_facets = construct_facet_map.get(normalized, [])

        for q in queries:
            candidate_results.extend(
                self.corpus.search_faceted(
                    query=q,
                    top_k=per_bucket_k,
                    categories=priority_categories,
                    protocols=protocol_facets,
                    constructs=construct_facets,
                    patterns=pattern_facets,
                )
            )
            candidate_results.extend(self.corpus.search(q, top_k=max(5, top_k)))

        # Deduplicate by document id, keep best reranked score
        best_by_id: Dict[str, tuple[SearchResult, float, int, int]] = {}
        for result in candidate_results:
            meta = result.document.metadata
            category = (meta.get("category") or "").lower()
            code = (meta.get("code") or "")
            description = (meta.get("description") or "").lower()
            project = (meta.get("project_name") or "").lower()
            tags = [str(t).lower() for t in (meta.get("tags") or [])]
            code_lower = code.lower()

            score = result.score

            # Category boost/penalty
            if category == "machine":
                score += 0.18
            elif category == "spec":
                score += 0.12
            elif category == "test":
                score += 0.10
            elif category == "full_project":
                score += 0.08
            elif category == "types":
                score += 0.04
            elif category in ("documentation", "manual", "tutorial", "advanced", "getting_started"):
                score -= 0.20

            # Prefer results that actually include code
            if code.strip():
                score += 0.08
            else:
                score -= 0.15

            # Keyword and tag boosts
            keyword_hits = 0
            for kw in keywords:
                kw = kw.lower()
                if kw in code_lower:
                    keyword_hits += 2
                if kw in description:
                    keyword_hits += 1
                if kw in project:
                    keyword_hits += 1
                if any(kw in tag for tag in tags):
                    keyword_hits += 2
            score += min(0.20, keyword_hits * 0.02)
            if normalized in protocol_keywords and keyword_hits == 0:
                # For known protocols, demote unrelated generic results.
                score -= 0.25

            strict_hits = 0
            for tok in strict_protocol_tokens.get(normalized, []):
                tok = tok.lower()
                if tok in code_lower:
                    strict_hits += 2
                if tok in description:
                    strict_hits += 1
                if tok in project:
                    strict_hits += 1
                if any(tok in tag for tag in tags):
                    strict_hits += 2

            # Protocol-structure heuristics
            if normalized in ("raft", "paxos", "two-phase commit", "2pc") and "machine " in code_lower:
                score += 0.04
            if normalized in ("two-phase commit", "2pc") and ("coordinator" in code_lower and "participant" in code_lower):
                score += 0.06
            if normalized == "raft" and ("leader" in code_lower and "follower" in code_lower):
                score += 0.06
            if normalized == "paxos" and ("proposer" in code_lower and "acceptor" in code_lower):
                score += 0.06

            doc_id = result.document.id
            prev = best_by_id.get(doc_id)
            if prev is None or score > prev[1]:
                best_by_id[doc_id] = (result, score, keyword_hits, strict_hits)

        ranked = sorted(best_by_id.values(), key=lambda x: x[1], reverse=True)

        # For known protocols, prefer entries with explicit keyword matches.
        # If no such entries exist, fall back to the full ranked set.
        if normalized in protocol_keywords:
            strict_ranked = [r for r in ranked if r[3] > 0]
            if strict_ranked:
                ranked = strict_ranked
            keyword_ranked = [r for r in ranked if r[2] > 0]
            if keyword_ranked:
                ranked = keyword_ranked

        for result, reranked_score, _keyword_hits, _strict_hits in ranked[:top_k]:
            context.examples.append({
                "name": result.document.metadata.get("name"),
                "description": result.document.metadata.get("description"),
                "code": result.document.metadata.get("code"),
                "project": result.document.metadata.get("project_name"),
                "category": result.document.metadata.get("category"),
                "score": reranked_score,
            })

        return context
    
    def search(self, query: str, top_k: int = 5) -> List[SearchResult]:
        """General search across all examples."""
        return self.corpus.search(query, top_k=top_k)
    
    def get_stats(self) -> Dict[str, Any]:
        """Get statistics about the corpus."""
        total = self.corpus.count()
        by_category = self.corpus.count_by_category()
        
        return {
            "total_examples": total,
            "indexed": self._indexed,
            "by_category": by_category,
        }
    
    def _extract_keywords(self, text: str, max_keywords: int = 10) -> str:
        """Extract keywords from text."""
        import re
        # Remove common words and extract meaningful terms
        words = re.findall(r'\b[A-Za-z]{3,}\b', text.lower())
        
        # Common words to skip
        stopwords = {
            'the', 'and', 'for', 'that', 'with', 'this', 'from', 'are',
            'will', 'can', 'has', 'have', 'should', 'when', 'each', 'all',
            'its', 'which', 'other', 'their', 'them', 'then', 'into',
            'been', 'more', 'not', 'but', 'also', 'any', 'may', 'some',
        }
        
        keywords = [w for w in words if w not in stopwords]
        
        # Get unique keywords, preserving order
        seen = set()
        unique = []
        for w in keywords:
            if w not in seen:
                seen.add(w)
                unique.append(w)
        
        return ' '.join(unique[:max_keywords])


# Singleton instance
_rag_service: Optional[RAGService] = None


def get_rag_service() -> RAGService:
    """Get the singleton RAG service instance."""
    global _rag_service
    if _rag_service is None:
        _rag_service = RAGService()
    return _rag_service
