using System;
using System.Collections;
using System.Collections.Generic;
using System.Linq;
using System.Text;
using PChecker.Runtime.Values.Exceptions;

#pragma warning disable CS1591 // Missing XML comment for publicly visible type or member

namespace PChecker.Runtime.Values
{
    public sealed class PSet : IPMutableValue, IReadOnlyList<IPValue>, ICollection<IPValue>
    {
        private readonly ISet<IPValue> set = new HashSet<IPValue>();

        // The hash of a frozen set, computed on first use (see GetHashCode).
        private int? frozenHashCode;
        private bool isFrozen;

        public PSet()
        {
        }

        public PSet(ISet<IPValue> set)
        {
            this.set = set;
        }

        private void ThrowIfFrozen()
        {
            if (isFrozen) throw new PFrozenMutationException();
        }

        /// <summary>
        /// A set that is not frozen can change, so its hash is computed on every call: a cached hash
        /// would go stale, and a set or map would then miss an element or key equal to it. A frozen
        /// set (a set element or map key, or part of one) cannot change, so it computes its hash once.
        /// </summary>
        public override int GetHashCode()
        {
            if (!isFrozen)
            {
                return ComputeHashCode();
            }

            return frozenHashCode ??= ComputeHashCode();
        }

        public IEnumerator<IPValue> GetEnumerator()
        {
            return set.GetEnumerator();
        }

        IEnumerator IEnumerable.GetEnumerator()
        {
            return GetEnumerator();
        }

        public bool Add(IPValue item)
        {
            ThrowIfFrozen();
            return set.Add(MutabilityHelper.FrozenCopy(item));
        }

        public void Clear()
        {
            ThrowIfFrozen();
            set.Clear();
        }

        public bool Contains(IPValue item)
        {
            return set.Contains(item);
        }

        public bool Remove(IPValue item)
        {
            ThrowIfFrozen();
            return set.Remove(item);
        }

        public int Count => set.Count;
        public bool IsReadOnly => false;

        public bool Equals(IPValue other)
        {
            return other is PSet otherSet
                   && set.SetEquals(otherSet.set);
        }

        public IPValue Clone()
        {
            var clone = new PSet(new HashSet<IPValue>());
            // Add stores a frozen copy of each element, so the element is copied once.
            foreach (var item in set) clone.Add(item);
            return clone;
        }

        public void Freeze()
        {
            foreach (var item in set) MutabilityHelper.EnsureFrozen(item);
            isFrozen = true;
        }

        private int ComputeHashCode()
        {
            return HashHelper.ComputeHash(set);
        }

        public override string ToString()
        {
            var sb = new StringBuilder();
            sb.Append("(");
            var sep = "";
            // Iterate in a deterministic order (the backing store is an unordered HashSet):
            // a stable ToString is required for reproducible hashing/logging.
            foreach (var value in set.OrderBy(v => v?.ToString() ?? string.Empty, System.StringComparer.Ordinal))
            {
                sb.Append(sep);
                sb.Append("<");
                sb.Append(value);
                sb.Append(">");
                sep = ", ";
            }

            sb.Append(")");
            return sb.ToString();
        }

        public string ToEscapedString()
        {
            var sb = new StringBuilder();
            sb.Append("(");
            var sep = "";
            foreach (var value in set)
            {
                var v = value == null ? "null" : value.ToEscapedString();
                sb.Append(sep);
                sb.Append("<");
                sb.Append(v);
                sb.Append(">");
                sep = ", ";
            }

            sb.Append(")");
            return sb.ToString();
        }

        public object ToDict()
        {
            return set.Select(value => value == null ? null : value.ToDict()).ToList();
        }

        public IPValue this[int index]
        {
            get => set.ElementAt(index);
            set => throw new Exception("Setting set elements using indexing is not allowed!");
        }
        public void UnionWith(IEnumerable<IPValue> other)
        {
            ThrowIfFrozen();
            set.UnionWith(other.Select(MutabilityHelper.FrozenCopy));
        }

        public void IntersectWith(IEnumerable<IPValue> other)
        {
            ThrowIfFrozen();
            set.IntersectWith(other);
        }

        public void ExceptWith(IEnumerable<IPValue> other)
        {
            ThrowIfFrozen();
            set.ExceptWith(other);
        }

        public void SymmetricExceptWith(IEnumerable<IPValue> other)
        {
            ThrowIfFrozen();
            // Elements of other that the set lacks are added: store frozen copies, as Add does.
            set.SymmetricExceptWith(other.Select(MutabilityHelper.FrozenCopy));
        }

        public bool IsSubsetOf(IEnumerable<IPValue> other)
        {
            return set.IsSubsetOf(other);
        }

        public bool IsSupersetOf(IEnumerable<IPValue> other)
        {
            return set.IsSupersetOf(other);
        }

        public bool IsProperSupersetOf(IEnumerable<IPValue> other)
        {
            return set.IsProperSupersetOf(other);
        }

        public bool IsProperSubsetOf(IEnumerable<IPValue> other)
        {
            return set.IsProperSubsetOf(other);
        }

        public bool Overlaps(IEnumerable<IPValue> other)
        {
            return set.Overlaps(other);
        }

        public bool SetEquals(IEnumerable<IPValue> other)
        {
            return set.SetEquals(other);
        }

        void ICollection<IPValue>.Add(IPValue item)
        {
            Add(item);
        }

        public void CopyTo(IPValue[] array, int arrayIndex)
        {
            set.CopyTo(array, arrayIndex);
        }
    }
}