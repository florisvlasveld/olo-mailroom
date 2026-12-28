//! What a search finds here and there, for a provider that has a search.

use super::*;

/// The same words find the same in the copy as they do there, or there more:
/// some servers know that boats are boats when there is one.
pub fn the_same_here_and_there(d: &Desk, all: &[&str], exact: bool) {
    // Looking the newest mail over first finds the same, in the same order.
    let same = |q: &Query| {
        for (most, newest) in [(1, 5), (3, 20), (10, 60), (1000, 60)] {
            let plain = d.store.find_after(q, most, usize::MAX >> 1).unwrap();
            assert_eq!(d.store.find_after(q, most, newest).unwrap(), plain, "{q:?}, {most} of the first {newest}");
        }
    };
    // (Words that are still being typed.)
    for (q, some) in [("co", true), ("from:mona co", true), ("-subject:spring co", true), ("{cover fold", true), ("before:2027/1/12 co", true), ("co ", false)] {
        let q = Query::read(q, &d.now);
        same(&q);
        assert_eq!(!d.store.find(&q, 10).unwrap().is_empty(), some, "{q:?}");
    }
    for q in all {
        let q = Query::read(q, &d.now);
        assert!(q.there().is_empty(), "{q:?}");
        let here: BTreeSet<i64> = d.store.find(&q, 1000).unwrap().iter().map(|e| e.thread).collect();
        same(&q);
        let (mut there, mut page) = (Vec::new(), None);
        loop {
            let (some, next) = sync::search(&d.store, &*d.api, &q, page.as_deref()).unwrap();
            there.extend(some);
            page = next;
            if page.is_none() {
                break;
            }
        }
        let mut all: BTreeSet<i64> = there.iter().copied().collect();
        assert_eq!(all.len(), there.len(), "twice in {q:?}");
        if !exact {
            all.retain(|t| here.contains(t));
        }
        assert_eq!(here, all, "{:?}: {:?}", q, here.symmetric_difference(&all).map(|t| d.store.conversation(*t).unwrap()[0].subject.clone()).collect::<Vec<_>>());
    }
}

/// A search brings mail that is older than the copy into it.
pub fn a_search_reaches_behind_the_copy(d: Desk) {
    d.round().unwrap();
    assert!(d.fill(&Settings { months: 1, ..Settings::default() }, 2000));
    let q = Query::read("eleven versions ", &d.now);
    assert!(d.store.find(&q, 10).unwrap().is_empty());
    let (found, _) = sync::search(&d.store, &*d.api, &q, None).unwrap();
    let found = found.into_iter().find(|t| d.store.conversation(*t).unwrap()[0].subject == "Book cover, the long version").expect("the one with these words");
    let l = d.store.conversation(found).unwrap();
    assert_eq!((l.len(), l[0].subject.as_str(), l.iter().filter(|l| l.kept != Kept::Head).count()), (7, "Book cover, the long version", 0));
    // Opening it fetches the rest.
    sync::conversation(&d.store, &*d.api, found).unwrap();
    assert!(d.store.conversation(found).unwrap().iter().all(|l| l.kept != Kept::Head));
    d.lists();
}
