using NUnit.Framework;
using PChecker.Runtime.Values;
using PChecker.Runtime.Values.Exceptions;

namespace UnitTests
{
    /// <summary>
    /// Sets and maps store frozen copies of their elements and keys, so the value a program used
    /// stays free to change. Looking it up again after it changes must use its new hash: a
    /// collection that is not frozen must not answer with a hash it cached before the change,
    /// whether the change is direct (an indexer, a set operation) or inside one of its elements.
    /// </summary>
    [TestFixture]
    public class CollectionHashTest
    {
        private static PSeq Seq(params int[] items)
        {
            var seq = new PSeq();
            foreach (var item in items)
            {
                seq.Add((PInt)item);
            }

            return seq;
        }

        private static PSet Set(params int[] items)
        {
            var set = new PSet();
            foreach (var item in items)
            {
                set.Add((PInt)item);
            }

            return set;
        }

        [Test]
        public void SeqKeyChangedThroughTheIndexerIsFoundUnderItsNewValue()
        {
            // m[s] = 10; assert s in m; s[0] = 2; m[s] = 20; assert m[s] == 20;
            var s = Seq(1);
            var m = new PMap();
            m[s] = (PInt)10;
            Assert.IsTrue(m.ContainsKey(s));

            s[0] = (PInt)2;
            Assert.IsFalse(m.ContainsKey(s), "the changed sequence was found under its old value");

            m[s] = (PInt)20;
            Assert.AreEqual(2, m.Count);
            Assert.IsTrue(m.ContainsKey(s), "the changed sequence was not found after storing it");
            Assert.AreEqual((PInt)20, m[s]);
            Assert.AreEqual((PInt)10, m[Seq(1)]);
        }

        [Test]
        public void SeqChangedInsideAnElementIsFoundUnderItsNewValue()
        {
            var s = new PSeq();
            s.Add(new PTuple((PInt)1, (PInt)1));
            var set = new PSet();
            set.Add(s);
            Assert.IsTrue(set.Contains(s));

            ((PTuple)s[0])[0] = (PInt)2;
            Assert.IsFalse(set.Contains(s), "the changed sequence was found under its old value");

            set.Add(s);
            Assert.AreEqual(2, set.Count);
            Assert.IsTrue(set.Contains(s), "the changed sequence was not found after storing it");
        }

        [Test]
        public void SeqChangedInsideAnInnerSeqIsFoundUnderItsNewValue()
        {
            var s = new PSeq();
            s.Add(Seq(1));
            var m = new PMap();
            m[s] = (PInt)1;
            Assert.IsTrue(m.ContainsKey(s));

            ((PSeq)s[0]).Add((PInt)2);
            Assert.IsFalse(m.ContainsKey(s), "the changed sequence was found under its old value");

            m[s] = (PInt)2;
            Assert.AreEqual((PInt)2, m[s]);
        }

        [Test]
        public void SetChangedBySetOperationsIsFoundUnderItsNewValue()
        {
            var a = Set(1, 2, 3);
            var outer = new PSet();
            outer.Add(a);
            Assert.IsTrue(outer.Contains(a));

            a.IntersectWith(new IPValue[] { (PInt)1, (PInt)2 });
            Assert.IsFalse(outer.Contains(a));
            outer.Add(a);
            Assert.IsTrue(outer.Contains(a), "the set was not found after IntersectWith");

            a.ExceptWith(new IPValue[] { (PInt)2 });
            outer.Add(a);
            Assert.IsTrue(outer.Contains(a), "the set was not found after ExceptWith");

            a.SymmetricExceptWith(new IPValue[] { (PInt)1, (PInt)4 });
            outer.Add(a);
            Assert.IsTrue(outer.Contains(a), "the set was not found after SymmetricExceptWith");
            Assert.AreEqual(4, outer.Count);
        }

        [Test]
        public void FrozenCollectionsHashAsTheirSources()
        {
            var seq = Seq(1, 2);
            var set = Set(3, 4);
            var map = new PMap();
            map[(PInt)5] = (PInt)6;

            foreach (var value in new IPValue[] { seq, set, map })
            {
                var frozen = MutabilityHelper.FrozenCopy(value);
                Assert.AreEqual(value.GetHashCode(), frozen.GetHashCode(), value.ToString());
                Assert.AreEqual(value.GetHashCode(), frozen.GetHashCode(), "the cached hash changed");
            }
        }

        [Test]
        public void FrozenSetRejectsEveryChange()
        {
            var set = Set(1, 2);
            set.Freeze();
            var others = new IPValue[] { (PInt)1, (PInt)5 };

            Assert.Throws<PFrozenMutationException>(() => set.Add((PInt)3));
            Assert.Throws<PFrozenMutationException>(() => set.Remove((PInt)1));
            Assert.Throws<PFrozenMutationException>(() => set.Clear());
            Assert.Throws<PFrozenMutationException>(() => set.UnionWith(others));
            Assert.Throws<PFrozenMutationException>(() => set.IntersectWith(others));
            Assert.Throws<PFrozenMutationException>(() => set.ExceptWith(others));
            Assert.Throws<PFrozenMutationException>(() => set.SymmetricExceptWith(others));
            Assert.IsTrue(set.SetEquals(new IPValue[] { (PInt)1, (PInt)2 }), "a rejected change changed the set");
        }

        [Test]
        public void FrozenMapRejectsEveryChange()
        {
            var map = new PMap();
            map[(PInt)1] = (PInt)10;
            map.Freeze();

            Assert.Throws<PFrozenMutationException>(() => map[(PInt)1] = (PInt)11);
            Assert.Throws<PFrozenMutationException>(() => map[(PInt)2] = (PInt)20);
            Assert.Throws<PFrozenMutationException>(() => map.Add((PInt)3, (PInt)30));
            Assert.Throws<PFrozenMutationException>(() => map.Remove((PInt)1));
            Assert.Throws<PFrozenMutationException>(() => map.Clear());
            Assert.AreEqual(1, map.Count, "a rejected change changed the map");
            Assert.AreEqual((PInt)10, map[(PInt)1], "a rejected change changed the map");
        }
    }
}
