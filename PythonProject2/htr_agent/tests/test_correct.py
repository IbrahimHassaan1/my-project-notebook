"""Unit tests for the lexicon corrector -- no TensorFlow, no network.

Reuses the notebook's hand-made n-best cases so the ported ``lexicon_decide``
behaves identically to the training-time corrector.
"""

from htr_agent.correct import (
    is_real_word,
    levenshtein,
    lexicon_decide,
    match_case,
    split_punct,
)


def test_levenshtein():
    assert levenshtein("world", "world") == 0
    assert levenshtein("kitten", "sitting") == 3


def test_helpers():
    assert split_punct("word,") == ("", "word", ",")
    assert match_case("world", "World") == "World"
    assert match_case("world", "WORLD") == "WORLD"
    assert is_real_word("world") is True


def test_already_a_real_word_is_untouched():
    decision = lexicon_decide([("world", -0.2), ("wold", -2.5)])
    assert decision["raw"] == "world"
    assert decision["final"] == "world"
    assert decision["changed"] is False
    assert decision["is_real"] is True


def test_second_beam_hypothesis_wins_when_close():
    decision = lexicon_decide([("wrold", -0.5), ("world", -1.2), ("would", -3.0)])
    assert decision["changed"] is True
    assert decision["source"] == "beam"
    assert decision["final"] == "world"


def test_spellcheck_when_alternative_is_too_unlikely():
    decision = lexicon_decide([("recieve", -0.3), ("receive", -6.0)])
    assert decision["source"] == "spellcheck"
    assert decision["final"] == "receive"


def test_number_is_never_touched():
    decision = lexicon_decide([("1962", -0.1)])
    assert decision["changed"] is False
    assert decision["is_real"] is True


def test_punctuation_is_never_touched():
    decision = lexicon_decide([(",", -0.1)])
    assert decision["changed"] is False


def test_unrecognisable_garbage_is_left_alone():
    decision = lexicon_decide([("xqzvbn", -0.1), ("xqzvbm", -0.2)])
    assert decision["changed"] is False


def test_empty_hypotheses():
    decision = lexicon_decide([])
    assert decision["raw"] == "" and decision["final"] == ""
